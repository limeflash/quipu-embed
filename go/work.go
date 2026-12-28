// What a call that writes needs to notice a Forget: docs/DESIGN.md, "Forget".
package quipuembed

import (
	"context"
	"encoding/json"
	"math/rand/v2"
	"strconv"
	"sync"
	"sync/atomic"
)

// The life of a record. Records of the core and of earlier wrappers begin at 1, far below the
// first; the last leaves room for all that Clear, Drop and SetEnabled add.
const (
	firstLife = 1 << 32
	lastLife  = 1 << 52
	lifeSpan  = 1 << 20
)

// forgets counts how often each person was forgotten here: a call from before that must write
// nothing.
type forgets struct {
	mu     sync.Mutex
	counts map[string]int
}

func (f *forgets) of(user string) int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.counts[user]
}

func (f *forgets) add(user string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.counts == nil {
		f.counts = map[string]int{}
	}
	f.counts[user]++
}

// work is one call of the app for one person.
type work struct {
	memory *Memory
	user   string
	before int // how often the person had been forgotten when it began
	// A Clear, a Drop or a SetEnabled ends it too, not only a Forget.
	exact bool
	// The epoch of the record it began with, zero while it has seen none. Only the goroutine that
	// does the work uses it.
	epoch int64
	// The record it began with is gone. Learn may look while the work it left behind goes on.
	ended atomic.Bool
}

// start comes first in a call that may write.
func (m *Memory) start(user string) *work {
	return &work{memory: m, user: user, before: m.forgets.of(user)}
}

// forgotten tells whether the person was forgotten since the work began, as far as is known here.
func (w *work) forgotten() bool {
	return w.ended.Load() || w.memory.forgets.of(w.user) != w.before
}

func stale() *Error {
	return &Error{Code: CodeStale, Detail: "something was erased after the call began"}
}

func (w *work) end() *Error {
	w.ended.Store(true)
	return stale()
}

// epochOf is zero for a damaged record: the core says what is wrong with it.
func epochOf(state json.RawMessage) int64 {
	epoch, _ := strconv.ParseInt(string(members(state)["epoch"]), 10, 64)
	return epoch
}

// find reads the record, if it is still the one the work began with.
func (w *work) find(ctx context.Context) (*record, error) {
	current, err := w.memory.load(ctx, w.user)
	if err != nil {
		return nil, err
	}
	if w.forgotten() {
		return nil, w.end()
	}
	if current == nil {
		if w.epoch != 0 {
			return nil, w.end()
		}
		return nil, nil
	}
	epoch := epochOf(current.state)
	if epoch == 0 {
		return current, nil
	}
	if w.epoch == 0 {
		w.epoch = epoch
	}
	switch grown := epoch - w.epoch; {
	case grown < 0 || grown > lifeSpan:
		return nil, w.end()
	case w.exact && grown > 0:
		// The person is still there, so what the work did still counts.
		return nil, stale()
	}
	return current, nil
}

// create begins the record of a person who has none, with nothing in it. This is the only save
// without a revision, so a Forget that comes before it cannot be followed by a note.
func (w *work) create(ctx context.Context) (json.RawMessage, error) {
	m := w.memory
	var empty pruneReply
	if err := m.invoke(ctx, "prune", nil, nil, &empty); err != nil {
		return nil, err
	}
	// Only has to differ from the others; it is no secret.
	epoch := firstLife + rand.Int64N(lastLife-firstLife)
	parts := members(empty.State)
	parts["epoch"] = json.RawMessage(strconv.FormatInt(epoch, 10))
	state, err := json.Marshal(parts)
	if err != nil {
		return nil, &Error{Code: CodeCore, Err: err}
	}
	if w.forgotten() {
		return nil, w.end()
	}
	saved, err := m.save(ctx, w.user, &stateReply{State: state}, 0)
	if err != nil {
		return nil, err
	}
	if saved {
		w.epoch = epoch
		return state, nil
	}
	// Someone else has begun it: go on with theirs. When it is gone again, the person was forgotten
	// meanwhile, or the store refuses what it should take. Beginning another could bring a note back.
	current, err := w.find(ctx)
	if err != nil {
		return nil, err
	}
	if current == nil {
		return nil, &Error{Code: CodeConflict}
	}
	return current.state, nil
}

// begins tells update what to do for a person without a record.
type begins bool

const (
	asItIs     begins = false // step gets nil and must give nothing to save
	withRecord begins = true  // one is begun, and step always gets a record
)

// update reads the record, lets step change it and saves what step gives, nothing for nil. When
// someone else wrote first, all of it is done again.
func (w *work) update(
	ctx context.Context, begin begins, step func(*record) (*stateReply, error),
) error {
	for range attempts {
		current, err := w.find(ctx)
		if err == nil && current == nil && begin == withRecord {
			if _, err = w.create(ctx); err == nil {
				current, err = w.find(ctx)
			}
		}
		if err != nil {
			return err
		}
		write, err := step(current)
		if err != nil {
			return err
		}
		if done := ctx.Err(); done != nil {
			return stopped(done)
		}
		if write == nil {
			return nil
		}
		if w.forgotten() {
			return w.end()
		}
		if current == nil {
			// A change of nothing that is there: no core gives one.
			return wrongReply()
		}
		saved, err := w.memory.save(ctx, w.user, write, current.rev)
		if err != nil || saved {
			return err
		}
	}
	return &Error{Code: CodeConflict}
}
