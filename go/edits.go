// What the person does by hand. Unlike Recall and Learn, these return errors.
package quipuembed

import (
	"context"
	"encoding/json"
)

// byHand applies one change to a fresh read, saves and counts it.
func (m *Memory) byHand(
	ctx context.Context, user, operation string, args map[string]any, more increments,
) ([]Change, error) {
	var changes []Change
	err := m.update(ctx, user, func(current *record) (*stateReply, error) {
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
	counted := changeCounts(changes)
	counted.add(more)
	m.countAfter(ctx, user, counted)
	return nonNil(changes), nil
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

// Export gives the whole record as JSON, nil when there is none.
func (n Notes) Export(ctx context.Context) (json.RawMessage, error) {
	return n.memory.read(ctx, n.user)
}

// Add writes a note by hand and asks the model for its group and person. A model that fails does
// not stop it: the note then gets the fallback group.
func (n Notes) Add(ctx context.Context, text string, options AddOptions) ([]Change, error) {
	m := n.memory
	current, err := m.load(ctx, n.user)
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
		return m.byHand(ctx, n.user, "add", plain, nil)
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
	// When the caller has stopped waiting, byHand returns that and saves nothing.
	if err != nil {
		return m.byHand(ctx, n.user, "add", plain, tokens.counts())
	}
	sorted := map[string]any{"text": text, "rules": rules, "people": people, "answer": answer}
	changes, err := m.byHand(ctx, n.user, "add", sorted, tokens.counts())
	if CodeOf(err) == CodeAnswer {
		return m.byHand(ctx, n.user, "add", plain, tokens.counts())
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
	return n.memory.byHand(ctx, n.user, "edit", args, nil)
}

// Remove removes a note; the message it came from cannot bring it back.
func (n Notes) Remove(ctx context.Context, id int64) ([]Change, error) {
	return n.memory.byHand(ctx, n.user, "remove", map[string]any{"id": id}, nil)
}

// Clear removes every note.
func (n Notes) Clear(ctx context.Context) error {
	m := n.memory
	removed := 0
	err := m.update(ctx, n.user, func(current *record) (*stateReply, error) {
		var cleared stateReply
		if err := m.invoke(ctx, "clear", current.data(), nil, &cleared); err != nil {
			return nil, err
		}
		removed = length(current.data(), "notes")
		return &cleared, nil
	})
	if err == nil && removed > 0 {
		m.countAfter(ctx, n.user, increments{"edited": int64(removed)})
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
	err := m.update(ctx, u.id, func(current *record) (*stateReply, error) {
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
	m.countAfter(ctx, u.id, undoCounts(result.Undone))
	return result, nil
}

// Drop removes what was learned from these conversations. It cannot be undone.
func (u *UserMemory) Drop(ctx context.Context, conversations []string) ([]Change, error) {
	if len(conversations) == 0 {
		return []Change{}, nil
	}
	// Saved even when no note goes: it stops a Learn from one of these conversations.
	return u.memory.byHand(ctx, u.id, "drop", map[string]any{"from": conversations}, nil)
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
	err := m.update(ctx, u.id, func(current *record) (*stateReply, error) {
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
	m.countAfter(ctx, u.id, counted)
	return nil
}

// Forget removes the record and the counters of the person.
func (u *UserMemory) Forget(ctx context.Context) error {
	_, err := guard(ctx, CodeStore, func() (struct{}, error) {
		return struct{}{}, u.memory.store.Forget(ctx, u.id)
	})
	return err
}
