// Notes the app already has, moved in without the model.
package quipuembed

import (
	"context"
	"encoding/json"
	"slices"
)

// importItem is an ImportNote as the core reads it.
type importItem struct {
	Text    string `json:"text"`
	Group   string `json:"group,omitempty"`
	Person  string `json:"person,omitempty"`
	Created int64  `json:"created,omitempty"` // left out: the date is not known
}

func importItems(notes []ImportNote) []importItem {
	items := make([]importItem, len(notes))
	for i, note := range notes {
		items[i] = importItem{Text: note.Text, Group: note.Group, Person: note.Person}
		// The zero time is far before 1970, which the core would refuse.
		if !note.Created.IsZero() {
			items[i].Created = note.Created.UnixMilli()
		}
	}
	return items
}

// Import moves in up to 200 notes the app already has, in one save and without the model. The
// results are in the order of the notes; a refused one does not stop the others. It may be
// repeated: a note that was taken before makes no second copy.
func (n Notes) Import(
	ctx context.Context, notes []ImportNote, options ImportOptions,
) ([]ImportResult, error) {
	if len(notes) == 0 {
		return []ImportResult{}, nil
	}
	m := n.memory
	// Before the rules: the app may take its time over them.
	w := m.start(n.user)
	rules, err := m.rulesFor(ctx, n.user)
	if err != nil {
		return nil, err
	}
	args := map[string]any{
		"notes": importItems(notes), "rules": rules, "people": nonNil(options.People),
	}
	var results []ImportResult
	// Nothing is counted: an import is the doing of neither the model nor the person.
	err = w.update(ctx, withRecord, func(current *record) (*stateReply, error) {
		var reply importReply
		if err := m.invoke(ctx, "import", current.data(), args, &reply); err != nil {
			return nil, m.importFailure(ctx, err)
		}
		results = reply.Results
		taken := func(result ImportResult) bool { return result.Reason == "" }
		if !slices.ContainsFunc(results, taken) {
			return nil, nil
		}
		return &reply.stateReply, nil
	})
	if err != nil {
		return nil, err
	}
	return nonNil(results), nil
}

// importFailure tells a core too old to know the call: its `input` is no mistake of the caller.
func (m *Memory) importFailure(ctx context.Context, err error) error {
	if CodeOf(err) != CodeInput || m.canImport(ctx) {
		return err
	}
	return &Error{Code: CodeUnsupported,
		Detail: "the core is too old for this call; no note was changed"}
}

// canImport asks the core for an import of nothing: one from before 0.3.0 refuses even that.
func (m *Memory) canImport(ctx context.Context) bool {
	data, err := m.core.call(ctx, []byte(`{"do":"import","notes":[]}`), callLimit)
	// A core that fails here has not said that it lacks the call.
	if err != nil {
		return true
	}
	var head replyHead
	return json.Unmarshal(data, &head) != nil || head.OK || head.Error != string(CodeInput)
}
