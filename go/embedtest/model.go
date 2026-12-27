package embedtest

import (
	"context"
	"slices"
	"sync"

	quipuembed "github.com/limeflash/quipu-embed/go"
)

const nothingNew = `{"said":[],"changes":[]}`

// Reply is one answer of the scripted model, or its error.
type Reply struct {
	Text                string
	TokensIn, TokensOut int64
	Err                 error
}

// Model gives the answers it was told to, in order; after the last one it finds nothing new.
// Its method Ask is a quipuembed.Model. It is safe for concurrent use.
type Model struct {
	mu       sync.Mutex
	replies  []Reply
	requests []quipuembed.ModelRequest
}

// NewModel makes a model that answers with these replies.
func NewModel(replies ...Reply) *Model {
	return &Model{replies: slices.Clone(replies)}
}

// Ask takes the next reply.
func (m *Model) Ask(
	_ context.Context, request quipuembed.ModelRequest,
) (quipuembed.ModelReply, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.requests = append(m.requests, request)
	reply := Reply{Text: nothingNew}
	if len(m.replies) > 0 {
		reply, m.replies = m.replies[0], m.replies[1:]
	}
	if reply.Err != nil {
		return quipuembed.ModelReply{}, reply.Err
	}
	return quipuembed.ModelReply{
		Text: reply.Text, TokensIn: reply.TokensIn, TokensOut: reply.TokensOut,
	}, nil
}

// Requests gives a copy of what the model was asked so far.
func (m *Model) Requests() []quipuembed.ModelRequest {
	m.mu.Lock()
	defer m.mu.Unlock()
	return slices.Clone(m.requests)
}
