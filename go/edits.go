// What the person does by hand. Unlike Recall and Learn, these return errors.
package quipuembed

import (
	"context"
	"encoding/json"
)

// apply makes one change by hand of a fresh read and saves it.
func (w *work) apply(
	ctx context.Context, begin begins, operation string, args map[string]any,
) ([]Change, error) {
	m := w.memory
	var changes []Change
	err := w.update(ctx, begin, func(current *record) (*stateReply, error) {
		var changed changeReply
		if err := m.invoke(ctx, operation, current.data(), args, &changed); err != nil {
			return nil, err
		}
		changes = changed.Changes
		return &changed.stateReply, nil
	})
	if err != nil {
		return nil, err
	}
	return nonNil(changes), nil
}

// byHand does the same and counts it.
func (m *Memory) byHand(
	ctx context.Context, user string, begin begins, operation string, args map[string]any,
) ([]Change, error) {
	w := m.start(user)
	changes, err := w.apply(ctx, begin, operation, args)
	if err == nil {
		m.countAfter(ctx, w, changeCounts(changes))
	}
	return changes, err
}

// stored is the record as the core reads it, for what only looks at it.
func (m *Memory) stored(ctx context.Context, user string, into any) error {
	state, err := m.read(ctx, user)
	if err != nil || state == nil {
		return err
	}
	if json.Unmarshal(state, into) != nil {
		return wrongReply()
	}
	return nil
}

func (m *Memory) notes(ctx context.Context, user string) ([]Note, error) {
	var state struct {
		Notes []Note `json:"notes"`
	}
	if err := m.stored(ctx, user, &state); err != nil {
		return nil, err
	}
	return nonNil(state.Notes), nil
}

// List gives the notes in the order of their ids.
func (n Notes) List(ctx context.Context) ([]Note, error) {
	return n.memory.notes(ctx, n.user)
}

// Export gives the whole record as JSON, nil when there is none. A person from whom nothing was
// learned may have an empty one.
func (n Notes) Export(ctx context.Context) (json.RawMessage, error) {
	return n.memory.read(ctx, n.user)
}

// Add writes a note by hand and asks the model for its group and person. A model that fails does
// not stop it: the note then gets the fallback group. CodeStale: notes were cleared, a conversation
// dropped or memory switched while the model was asked, or everything was forgotten. The note was not
// written.
func (n Notes) Add(ctx context.Context, text string, options AddOptions) ([]Change, error) {
	m := n.memory
	w := m.start(n.user)
	// Written before a Clear, the note must not come after it. Without the model there is no time
	// in which one could come between.
	w.exact = !options.NoModel
	current, err := w.find(ctx)
	if err != nil {
		return nil, err
	}
	state := current.data()
	rules, err := m.rulesFor(ctx, n.user)
	if err != nil {
		return nil, err
	}
	people := nonNil(options.People)
	plain := map[string]any{
		"text": text, "rules": rules, "people": people, "group": "", "person": "",
	}
	// A dry run: a note the core refuses, a password for one, must not reach the model.
	var dry changeReply
	if err := m.invoke(ctx, "add", state, plain, &dry); err != nil {
		return nil, err
	}
	if options.NoModel {
		changes, err := w.apply(ctx, withRecord, "add", plain)
		if err == nil {
			m.countAfter(ctx, w, changeCounts(changes))
		}
		return changes, err
	}
	if current == nil {
		if state, err = w.create(ctx); err != nil {
			return nil, err
		}
	}
	var prompt promptReply
	sort := map[string]any{"text": text, "rules": rules, "people": people, "schema": true}
	if err := m.invoke(ctx, "sort", state, sort, &prompt); err != nil {
		return nil, err
	}
	tokens := &spent{}
	answer, err := within(ctx, m.limits.Learn, func(ctx context.Context) (string, error) {
		return m.askModel(ctx, n.user, &prompt, tokens)
	})
	// When the caller has stopped waiting, apply returns that and saves nothing.
	var changes []Change
	answered := err == nil
	if answered {
		sorted := map[string]any{"text": text, "rules": rules, "people": people, "answer": answer}
		changes, err = w.apply(ctx, asItIs, "add", sorted)
	}
	if !answered || CodeOf(err) == CodeAnswer {
		changes, err = w.apply(ctx, asItIs, "add", plain)
	}
	// The model was paid for also when the note could not be saved.
	if counted := tokens.counts(); err == nil || counted["tokensIn"]+counted["tokensOut"] > 0 {
		counted.add(changeCounts(changes))
		m.countAfter(ctx, w, counted)
	}
	return changes, err
}

// Edit corrects the text of a note. An empty group keeps the group it has.
func (n Notes) Edit(ctx context.Context, id int64, text, group string) ([]Change, error) {
	rules, err := n.memory.rulesFor(ctx, n.user)
	if err != nil {
		return nil, err
	}
	args := map[string]any{"id": id, "text": text, "rules": rules}
	if group != "" {
		args["group"] = group
	}
	return n.memory.byHand(ctx, n.user, asItIs, "edit", args)
}

// Remove removes a note; the message it came from cannot bring it back.
func (n Notes) Remove(ctx context.Context, id int64) ([]Change, error) {
	return n.memory.byHand(ctx, n.user, asItIs, "remove", map[string]any{"id": id})
}

// Clear removes every note.
func (n Notes) Clear(ctx context.Context) error {
	m := n.memory
	removed := 0
	w := m.start(n.user)
	err := w.update(ctx, withRecord, func(current *record) (*stateReply, error) {
		var cleared stateReply
		if err := m.invoke(ctx, "clear", current.data(), nil, &cleared); err != nil {
			return nil, err
		}
		removed = length(current.data(), "notes")
		return &cleared, nil
	})
	if err == nil && removed > 0 {
		m.countAfter(ctx, w, increments{"edited": int64(removed)})
	}
	return err
}

// Undo takes back changes by their numbers.
func (u *UserMemory) Undo(ctx context.Context, numbers []int64) (UndoResult, error) {
	m := u.memory
	result := UndoResult{Undone: []Change{}, Refused: []UndoRefusal{}}
	if len(numbers) == 0 {
		return result, nil
	}
	w := m.start(u.id)
	err := w.update(ctx, asItIs, func(current *record) (*stateReply, error) {
		var reply undoReply
		if err := m.invoke(ctx, "undo", current.data(), map[string]any{"n": numbers}, &reply); err != nil {
			return nil, err
		}
		result = UndoResult{Undone: nonNil(reply.Undone), Refused: nonNil(reply.Refused)}
		if len(reply.Undone) == 0 {
			return nil, nil
		}
		return &reply.stateReply, nil
	})
	if err != nil {
		return UndoResult{}, err
	}
	m.countAfter(ctx, w, undoCounts(result.Undone))
	return result, nil
}

// Drop removes what was learned from these conversations. It cannot be undone.
func (u *UserMemory) Drop(ctx context.Context, conversations []string) ([]Change, error) {
	if len(conversations) == 0 {
		return []Change{}, nil
	}
	// Saved even when no note goes: it stops a Learn from one of these conversations.
	return u.memory.byHand(ctx, u.id, withRecord, "drop", map[string]any{"from": conversations})
}

// Enabled tells whether memory is switched on.
func (u *UserMemory) Enabled(ctx context.Context) (bool, error) {
	state := struct {
		On bool `json:"on"`
	}{On: true}
	if err := u.memory.stored(ctx, u.id, &state); err != nil {
		return false, err
	}
	return state.On, nil
}

// SetEnabled switches memory on or off.
func (u *UserMemory) SetEnabled(ctx context.Context, on bool, options EnabledOptions) error {
	m := u.memory
	turned, removed := false, 0
	w := m.start(u.id)
	err := w.update(ctx, withRecord, func(current *record) (*stateReply, error) {
		state := current.data()
		turned, removed = switchedOn(state) != on, 0
		if options.Clear {
			removed = length(state, "notes")
			var cleared stateReply
			if err := m.invoke(ctx, "clear", state, nil, &cleared); err != nil {
				return nil, err
			}
			state = cleared.State
		}
		var switched stateReply
		if err := m.invoke(ctx, "switch", state, map[string]any{"on": on}, &switched); err != nil {
			return nil, err
		}
		return &switched, nil
	})
	if err != nil {
		return err
	}
	counted := increments{}
	if removed > 0 {
		counted["edited"] = int64(removed)
	}
	if turned && on {
		counted["turnedOn"] = 1
	} else if turned {
		counted["turnedOff"] = 1
	}
	m.countAfter(ctx, w, counted)
	return nil
}

// Forget removes the record and the counters of the person. What began before it writes no note
// after it: a Learn gives an empty result, a change by hand CodeStale. docs/DESIGN.md, "Forget", says
// what remains between processes.
func (u *UserMemory) Forget(ctx context.Context) error {
	_, err := guard(ctx, CodeStore, func() (struct{}, error) {
		// Before the store erases: work that has not seen it saves over a revision that is then erased.
		u.memory.forgets.add(u.id)
		return struct{}{}, u.memory.store.Forget(ctx, u.id)
	})
	return err
}
