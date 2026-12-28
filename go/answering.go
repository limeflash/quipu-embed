// Recall and Learn, the two operations around an answer of the assistant. Neither fails the
// answer: the reason is in Err.
package quipuembed

import (
	"context"
	"slices"
	"sync"
	"time"
)

// spent counts the tokens of the model. A call that was left behind may add to it late.
type spent struct {
	mu      sync.Mutex
	in, out int64
}

func (s *spent) add(reply ModelReply) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.in += reply.TokensIn
	s.out += reply.TokensOut
}

func (s *spent) counts() increments {
	s.mu.Lock()
	defer s.mu.Unlock()
	return increments{"tokensIn": s.in, "tokensOut": s.out}
}

// rulesFor asks the app for the rules of a person.
func (m *Memory) rulesFor(ctx context.Context, user string) (Rules, error) {
	return guard(ctx, CodeCore, func() (Rules, error) { return m.rules(user), nil })
}

// askModel makes one call of the model and notes its tokens, so that they count even when what
// follows fails.
func (m *Memory) askModel(
	ctx context.Context, user string, prompt *promptReply, tokens *spent,
) (string, error) {
	answer, err := guard(ctx, CodeModel, func() (ModelReply, error) {
		return m.model(ctx, ModelRequest{
			UserID: user, System: prompt.System, User: prompt.User, Schema: prompt.Schema,
		})
	})
	if err != nil {
		return "", err
	}
	tokens.add(answer)
	return answer.Text, nil
}

func (m *Memory) since(start time.Time) int64 {
	return max(0, m.now().Sub(start).Milliseconds())
}

// Recall gives what the assistant should know before it answers the message. It returns within
// Limits.Recall.
func (u *UserMemory) Recall(ctx context.Context, message string) RecallResult {
	m := u.memory
	started := m.now()
	reply, err := within(ctx, m.limits.Recall, func(ctx context.Context) (recallReply, error) {
		var reply recallReply
		current, err := m.load(ctx, u.id)
		if err != nil {
			return reply, err
		}
		// Too late for an answer: do not spend a call of the core on it.
		if done := ctx.Err(); done != nil {
			return reply, stopped(done)
		}
		err = m.invoke(ctx, "recall", current.data(), map[string]any{"message": message}, &reply)
		return reply, err
	})

	result := RecallResult{Used: []UsedNote{}, Err: outcome(err)}
	if err == nil {
		result.Block, result.Used, result.Total = reply.Block, nonNil(reply.Used), reply.Total
	}

	counted := increments{"answers": 1, "withMemory": 0, "recallMs": m.since(started)}
	if result.Block != "" {
		counted["withMemory"] = 1
	}
	counted.fail(result.Err)
	day := m.today()
	// The result is ready: nothing from here on is inside recallMs or the limit.
	m.after(ctx, func(ctx context.Context) {
		m.count(ctx, u.id, day, counted)
		if err == nil && reply.Stale {
			// A cleaning that fails is done by a later call, or by Purge.
			_, _ = m.clean(ctx, u.id, false)
		}
	})
	return result
}

func nothingLearned(asked Asked) LearnResult {
	return LearnResult{Changes: []Change{}, Refused: []Refusal{}, Asked: asked}
}

// Learn remembers what is worth remembering from a message. It is meant to run beside the answer
// and returns within Limits.Learn.
func (u *UserMemory) Learn(ctx context.Context, input LearnInput) LearnResult {
	m := u.memory
	started := m.now()
	// The call may outlive this function, and the caller keeps its list.
	input.People = slices.Clone(input.People)
	tokens := &spent{}
	result, err := within(ctx, m.limits.Learn, func(ctx context.Context) (LearnResult, error) {
		return m.learnOnce(ctx, u.id, input, tokens)
	})
	if err != nil {
		result = nothingLearned(AskedNothing)
		result.Err = outcome(err)
	}

	counted := tokens.counts()
	counted["learns"] = 1
	counted["learnMs"] = m.since(started)
	counted.add(changeCounts(result.Changes))
	counted.fail(result.Err)
	m.countAfter(ctx, u.id, counted)
	return result
}

// learnOnce reads, asks the model and applies the answer to a fresh read.
func (m *Memory) learnOnce(
	ctx context.Context, user string, input LearnInput, tokens *spent,
) (LearnResult, error) {
	var none LearnResult
	first, err := m.load(ctx, user)
	if err != nil {
		return none, err
	}
	seen := first.data()
	rules, err := m.rulesFor(ctx, user)
	if err != nil {
		return none, err
	}
	people := nonNil(input.People)
	var prompt promptReply
	err = m.invoke(ctx, "prepare", seen, map[string]any{
		"message": input.Message, "before": input.Before, "people": people, "rules": rules,
		"schema": true,
	}, &prompt)
	if err != nil {
		return none, err
	}
	if first != nil && !switchedOn(seen) {
		return nothingLearned(prompt.Asked), nil
	}
	answer, err := m.askModel(ctx, user, &prompt, tokens)
	if err != nil {
		return none, err
	}

	var result LearnResult
	err = m.update(ctx, user, func(current *record) (*stateReply, error) {
		// Removed while the model was thinking: it stays removed.
		if first != nil && current == nil {
			result = nothingLearned(prompt.Asked)
			return nil, nil
		}
		var applied applyReply
		err := m.invoke(ctx, "apply", current.data(), map[string]any{
			"message": input.Message, "people": people, "rules": rules,
			"answer": answer, "seen": seen, "from": input.From,
		}, &applied)
		if err != nil {
			return nil, err
		}
		result = LearnResult{
			Changes: nonNil(applied.Changes), Refused: nonNil(applied.Refused), Asked: applied.Asked,
		}
		dropped := current != nil && length(current.state, "log") > length(applied.State, "log")
		if len(applied.Changes) == 0 && !dropped {
			return nil, nil
		}
		return &applied.stateReply, nil
	})
	return result, err
}
