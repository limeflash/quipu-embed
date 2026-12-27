// The record of one person, as it is read from the store and written back.
package quipuembed

import (
	"bytes"
	"context"
	"encoding/json"
	"unicode/utf8"
)

const attempts = 3

type record struct {
	state json.RawMessage
	rev   int64
}

// data is the state to give to the core: nil when there is no record.
func (r *record) data() json.RawMessage {
	if r == nil {
		return nil
	}
	return r.state
}

// isRecord tells a JSON object with something in it. A record that says nothing is damaged, not an
// empty memory: the core would take it for a new person and the next save would write over it.
func isRecord(data []byte) bool {
	if !utf8.Valid(data) || !json.Valid(data) {
		return false
	}
	inside, object := bytes.CutPrefix(bytes.TrimSpace(data), []byte("{"))
	return object && !bytes.HasPrefix(bytes.TrimSpace(inside), []byte("}"))
}

// members splits a record without reading what is inside it.
func members(state json.RawMessage) map[string]json.RawMessage {
	var parts map[string]json.RawMessage
	// The record was checked when it was read; no record has no members.
	_ = json.Unmarshal(state, &parts)
	return parts
}

// switchedOn is false only for a record that says so.
func switchedOn(state json.RawMessage) bool {
	return string(members(state)["on"]) != "false"
}

// length is the number of items in one list of the record.
func length(state json.RawMessage, name string) int {
	var list []json.RawMessage
	_ = json.Unmarshal(members(state)[name], &list)
	return len(list)
}

func (m *Memory) load(ctx context.Context, user string) (*record, error) {
	found, err := guard(ctx, CodeStore, func() (*Record, error) {
		return m.store.Load(ctx, user)
	})
	if err != nil || found == nil {
		return nil, err
	}
	state := []byte(found.Data)
	if !isRecord(state) {
		return nil, &Error{Code: CodeState}
	}
	return &record{state, found.Rev}, nil
}

// update reads the record, lets step change it and saves what step gives, nothing for nil. When
// someone else wrote first, all of it is done again.
func (m *Memory) update(
	ctx context.Context, user string, step func(*record) (*stateReply, error),
) error {
	for range attempts {
		current, err := m.load(ctx, user)
		if err != nil {
			return err
		}
		write, err := step(current)
		if err != nil {
			return err
		}
		// Nothing is saved for a caller that has stopped waiting: this check, right before the
		// save, is what keeps work that was left behind from writing.
		if done := ctx.Err(); done != nil {
			return stopped(done)
		}
		if write == nil {
			return nil
		}
		var rev int64
		if current != nil {
			rev = current.rev
		}
		saved, err := guard(ctx, CodeStore, func() (bool, error) {
			return m.store.Save(ctx, user, string(write.State), rev, write.purgeTime())
		})
		if err != nil || saved {
			return err
		}
	}
	return &Error{Code: CodeConflict}
}

// read gives the record as the core reads it: checked, and without what is more than a day old.
// It is nil when there is no record.
func (m *Memory) read(ctx context.Context, user string) (json.RawMessage, error) {
	current, err := m.load(ctx, user)
	if err != nil || current == nil {
		return nil, err
	}
	var pruned pruneReply
	if err := m.invoke(ctx, "prune", current.state, nil, &pruned); err != nil {
		return nil, err
	}
	return pruned.State, nil
}

// clean saves the record without old log entries. With always an unchanged one is saved too, which
// corrects the purgeAt kept beside it. It gives false when there is no record.
func (m *Memory) clean(ctx context.Context, user string, always bool) (bool, error) {
	found := false
	err := m.update(ctx, user, func(current *record) (*stateReply, error) {
		found = current != nil
		if !found {
			return nil, nil
		}
		var pruned pruneReply
		if err := m.invoke(ctx, "prune", current.state, nil, &pruned); err != nil {
			return nil, err
		}
		if !always && !pruned.Changed {
			return nil, nil
		}
		return &pruned.stateReply, nil
	})
	return found && err == nil, err
}
