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
	w := m.start(u.id)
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
		m.count(ctx, w, day, counted)
		if err == nil && reply.Stale {
			// A cleaning that fails is done by a later call, or by Purge.
			_, _ = m.clean(ctx, w, false)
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
	w := m.start(u.id)
	result, err := within(ctx, m.limits.Learn, func(ctx context.Context) (LearnResult, error) {
		return m.learnOnce(ctx, w, input, tokens)
	})
	if err != nil {
		result = nothingLearned(AskedNothing)
		// Forgotten meanwhile: it stays forgotten, and that is no failure.
		if !w.ended.Load() {
			result.Err = outcome(err)
		}
	}

	counted := tokens.counts()
	counted["learns"] = 1
	counted["learnMs"] = m.since(started)
	counted.add(changeCounts(result.Changes))
	counted.fail(result.Err)
	m.countAfter(ctx, w, counted)
	return result
}

// learnOnce reads, asks the model and applies the answer to a fresh read.
func (m *Memory) learnOnce(
	ctx context.Context, w *work, input LearnInput, tokens *spent,
) (LearnResult, error) {
	var none LearnResult
	first, err := w.find(ctx)
	if err != nil {
		return none, err
	}
	seen := first.data()
	if first == nil {
		// Before the model is asked: a Forget while it thinks must have something to remove.
		if seen, err = w.create(ctx); err != nil {
			return none, err
		}
	}
	rules, err := m.rulesFor(ctx, w.user)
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
	if !switchedOn(seen) {
		return nothingLearned(prompt.Asked), nil
	}
	answer, err := m.askModel(ctx, w.user, &prompt, tokens)
	if err != nil {
		return none, err
	}

	var result LearnResult
	err = w.update(ctx, asItIs, func(current *record) (*stateReply, error) {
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
		dropped := length(current.state, "log") > length(applied.State, "log")
		if len(applied.Changes) == 0 && !dropped {
			return nil, nil
		}
		return &applied.stateReply, nil
	})
	if err != nil && w.ended.Load() {
		// Forgotten while the model was thinking: it stays forgotten.
		return nothingLearned(prompt.Asked), nil
	}
	return result, err
}
