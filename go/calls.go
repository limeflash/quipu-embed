// The requests to the core and its replies, as docs/DESIGN.md describes them.
package quipuembed

import (
	"context"
	"encoding/json"
	"errors"
	"maps"
	"time"
)

type replyHead struct {
	OK    bool `json:"ok"`
	Error any  `json:"error"`
}

func (h *replyHead) head() *replyHead { return h }

// reply is a struct that one operation of the core is read into.
type reply interface{ head() *replyHead }

// stateReply is a reply that gives the record back.
type stateReply struct {
	replyHead
	State   json.RawMessage `json:"state"` // kept as written, so that no field is lost
	PurgeAt *int64          `json:"purgeAt"`
}

func (s *stateReply) written() *stateReply { return s }

func (s *stateReply) purgeTime() time.Time {
	if s.PurgeAt == nil {
		return time.Time{}
	}
	return time.UnixMilli(*s.PurgeAt)
}

type changeReply struct {
	stateReply
	Changes []Change `json:"changes"`
}

type applyReply struct {
	changeReply
	Refused []Refusal `json:"refused"`
	Asked   Asked     `json:"asked"`
}

type importReply struct {
	stateReply
	Results []ImportResult `json:"results"`
}

type undoReply struct {
	stateReply
	Undone  []Change      `json:"undone"`
	Refused []UndoRefusal `json:"refused"`
}

type pruneReply struct {
	stateReply
	Changed bool `json:"changed"`
}

type recallReply struct {
	replyHead
	Block string     `json:"block"`
	Used  []UsedNote `json:"used"`
	Total int        `json:"total"`
	Stale bool       `json:"stale"`
}

type promptReply struct {
	replyHead
	System string `json:"system"`
	User   string `json:"user"`
	Schema string `json:"schema"` // only from a core that knows the argument
	Asked  Asked  `json:"asked"`
}

type asksReply struct {
	replyHead
	Asked Asked `json:"asked"`
}

type coreLimits struct {
	Notes int `json:"notes"`
	Text  int `json:"text"`
	Block int `json:"block"`
}

// invoke makes one call of the core with the common input filled in, and reads the reply into
// into. State is nil when there is no record.
func (m *Memory) invoke(
	ctx context.Context, operation string, state json.RawMessage, args map[string]any, into reply,
) error {
	// Before a note is given, changed or sent to the model: does this core fit?
	if _, err := m.Version(ctx); err != nil {
		return err
	}
	request := map[string]any{
		"do":     operation,
		"state":  state,
		"now":    m.now().UnixMilli(),
		"limits": coreLimits{m.limits.Notes, m.limits.Text, m.limits.Block},
	}
	maps.Copy(request, args)
	data, err := json.Marshal(request)
	if err != nil {
		return &Error{Code: CodeCore, Err: err}
	}
	limit := callLimit
	if operation == "import" {
		limit = importLimit
	}
	answer, err := m.core.call(ctx, data, limit)
	if err != nil {
		return coreFailed(err)
	}
	// The error of the decoder is not kept: it may quote the reply.
	if json.Unmarshal(answer, into) != nil {
		return wrongReply()
	}
	if head := into.head(); !head.OK {
		return &Error{Code: coreCode(head.Error)}
	}
	// An empty record must never be saved.
	if given, ok := into.(interface{ written() *stateReply }); ok && !isRecord(given.written().State) {
		return wrongReply()
	}
	return nil
}

func wrongReply() error {
	return &Error{Code: CodeCore, Err: errors.New("the reply of the core is not what the call gives")}
}
