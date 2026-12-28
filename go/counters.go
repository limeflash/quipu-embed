// The counters of the statistics, and the jobs that follow an answer.
package quipuembed

import (
	"context"
	"sync"
	"time"
)

// afterTimeout is what a job after an answer is given.
const afterTimeout = 5 * time.Second

const failedPrefix = "failed_"

type increments map[string]int64

func (i increments) add(more increments) {
	for name, value := range more {
		i[name] += value
	}
}

// fail counts the failure of a Recall or a Learn by its code.
func (i increments) fail(err error) {
	if err != nil {
		i[failedPrefix+string(CodeOf(err))] = 1
	}
}

// changeCounts counts what the model did apart from what the person did by hand.
func changeCounts(changes []Change) increments {
	byModel := map[string]string{"add": "added", "replace": "replaced", "remove": "removed"}
	counts := increments{}
	for _, change := range changes {
		if change.By == "model" {
			counts[byModel[change.Do]]++
		} else {
			counts["edited"]++
		}
	}
	return counts
}

func undoCounts(undone []Change) increments {
	counts := increments{}
	for _, change := range undone {
		if change.By == "model" {
			counts["undone"]++
		} else {
			counts["edited"]++
		}
	}
	return counts
}

func (m *Memory) today() string {
	return m.now().In(m.location).Format(dayLayout)
}

// count writes one row of counters, unless the person was forgotten meanwhile. Statistics never
// break a call.
func (m *Memory) count(ctx context.Context, w *work, day string, counted increments) {
	if len(counted) == 0 || w.forgotten() {
		return
	}
	_, _ = guard(ctx, CodeStore, func() (struct{}, error) {
		return struct{}{}, m.store.Count(ctx, w.user, day, counted)
	})
}

func (m *Memory) countAfter(ctx context.Context, w *work, counted increments) {
	if len(counted) == 0 {
		return
	}
	// The day is that of the call, also when the job runs later.
	day := m.today()
	m.after(ctx, func(ctx context.Context) { m.count(ctx, w, day, counted) })
}

// after runs what follows an answer: in Background when there is one, else now. The job does not
// stop when the context of the call is cancelled, and nothing in it fails the call.
func (m *Memory) after(ctx context.Context, job func(context.Context)) {
	kept := context.WithoutCancel(ctx)
	// Once, so that a Background that panics does not lose the job or run it twice.
	run := sync.OnceFunc(func() {
		// Made here: the time starts when the job does, not when it is handed over.
		ctx, cancel := context.WithTimeout(kept, afterTimeout)
		defer cancel()
		defer func() { _ = recover() }()
		job(ctx)
	})
	if m.background == nil {
		run()
		return
	}
	defer func() {
		if recover() != nil {
			run()
		}
	}()
	m.background(run)
}
