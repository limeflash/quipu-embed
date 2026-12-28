// Package quipuembed is memory for the assistant inside an app: the app keeps the data and calls
// the model, the WebAssembly core decides what is worth remembering and checks what the model
// proposes.
package quipuembed

import (
	"context"
	"math"
	"slices"
	"strings"
	"sync/atomic"
	"time"
)

// Options make a Memory. Wasm, Store and Model are required.
type Options struct {
	Wasm  []byte // a core whose contract this package works with; see Memory.Version
	Store Store
	Model Model
	Rules Rules
	// RulesFor, when given, is used instead of Rules.
	RulesFor func(user string) Rules
	Limits   Limits
	Location *time.Location // where a day of the statistics begins; nil: UTC
	Now      func() time.Time
	// Background, when given, takes the counters and the cleaning that follow an answer, so
	// that the call does not wait for them. It must run the job; the job may run at any time.
	Background func(job func())
}

// Limits bound the notes and the time. Zero means the default.
type Limits struct {
	Notes  int           // notes of one person, 200
	Text   int           // characters of a note, 400
	Block  int           // characters of the block of Recall, 6000
	Learn  time.Duration // 20 seconds
	Recall time.Duration // 300 milliseconds
}

const defaultPurge = 100

func (l Limits) withDefaults() (Limits, error) {
	if l.Notes < 0 || l.Text < 0 || l.Block < 0 || l.Learn < 0 || l.Recall < 0 {
		return l, badInput("limits must not be negative")
	}
	if l.Notes == 0 {
		l.Notes = 200
	}
	if l.Text == 0 {
		l.Text = 400
	}
	if l.Block == 0 {
		l.Block = 6000
	}
	if l.Learn == 0 {
		l.Learn = 20 * time.Second
	}
	if l.Recall == 0 {
		l.Recall = 300 * time.Millisecond
	}
	return l, nil
}

// Memory is the memory of the people of one app, over one Store. It is safe for concurrent use.
type Memory struct {
	// Admin is what the owner of the app sees: numbers, never notes.
	Admin Admin

	store      Store
	model      Model
	rules      func(user string) Rules
	limits     Limits
	location   *time.Location
	now        func() time.Time
	background func(job func())
	core       core
	version    atomic.Pointer[CoreVersion] // nil until the core has said it
	forgets    forgets
}

// Admin gives the statistics of the owner.
type Admin struct{ memory *Memory }

// UserMemory is the memory of one person.
type UserMemory struct {
	// Notes is what the person does with single notes.
	Notes Notes

	memory *Memory
	id     string
}

// Notes reads and edits the notes of one person by hand.
type Notes struct {
	memory *Memory
	user   string
}

// New makes a Memory. The core is compiled on the first call.
func New(options Options) (*Memory, error) {
	if len(options.Wasm) == 0 {
		return nil, badInput("New needs Store, Model and Wasm")
	}
	memory, err := newMemory(options, nil)
	if err != nil {
		return nil, err
	}
	memory.core = newWasmCore(options.Wasm)
	return memory, nil
}

// newMemory takes the core apart from the options, so that tests can put another in its place.
func newMemory(options Options, used core) (*Memory, error) {
	if options.Store == nil || options.Model == nil {
		return nil, badInput("New needs Store, Model and Wasm")
	}
	limits, err := options.Limits.withDefaults()
	if err != nil {
		return nil, err
	}
	memory := &Memory{
		store:      options.Store,
		model:      options.Model,
		rules:      options.RulesFor,
		limits:     limits,
		location:   options.Location,
		now:        options.Now,
		background: options.Background,
		core:       used,
	}
	if memory.rules == nil {
		rules := options.Rules
		rules.Groups = slices.Clone(rules.Groups)
		memory.rules = func(string) Rules { return rules }
	}
	if memory.location == nil {
		memory.location = time.UTC
	}
	if memory.now == nil {
		memory.now = time.Now
	}
	memory.Admin = Admin{memory}
	return memory, nil
}

// ForUser gives the memory of one person. An empty id is an error.
func (m *Memory) ForUser(id string) (*UserMemory, error) {
	if strings.TrimSpace(id) == "" {
		return nil, badInput("the user id is empty")
	}
	return &UserMemory{Notes: Notes{m, id}, memory: m, id: id}, nil
}

// Asks tells whether the person directly asks to remember or to forget, without the model and
// the store. When the core fails it says nothing: the Learn that follows reports the failure.
func (m *Memory) Asks(ctx context.Context, message string) Asked {
	var reply asksReply
	if err := m.invoke(ctx, "asks", nil, map[string]any{"message": message}, &reply); err != nil {
		return AskedNothing
	}
	return reply.Asked
}

// Purge cleans the records that are due, one after another, at most limit of them (0: 100). It is
// for a scheduled job. A record that cannot be cleaned stays due and is counted in Failed.
func (m *Memory) Purge(ctx context.Context, limit int) (PurgeResult, error) {
	var result PurgeResult
	if limit < 0 {
		return result, badInput("limit must be a positive integer")
	}
	if limit == 0 {
		limit = defaultPurge
	}
	// A core that does not fit is one error, not a failure of every record.
	if _, err := m.Version(ctx); err != nil {
		return result, err
	}
	// One more than asked for, to tell whether anything is left.
	asked := limit
	if asked < math.MaxInt {
		asked++
	}
	due, err := guard(ctx, CodeStore, func() ([]string, error) {
		return m.store.Due(ctx, m.now(), asked)
	})
	if err != nil {
		return result, err
	}
	result.More = len(due) > limit
	for _, user := range due[:min(limit, len(due))] {
		// What is left would only be counted as failed.
		if done := ctx.Err(); done != nil {
			result.More = true
			return result, stopped(done)
		}
		switch found, err := m.clean(ctx, m.start(user), true); {
		case err != nil:
			result.Failed++
		case found:
			result.Cleaned++
		}
	}
	return result, nil
}

// Close waits for the calls of the core that run, stops them after five seconds, and frees it.
// Later calls of the core fail with CodeCore. It is safe to call twice.
func (m *Memory) Close() error {
	return m.core.close()
}
