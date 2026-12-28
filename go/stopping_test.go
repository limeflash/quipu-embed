// Cancelling, deadlines, late answers and panics.
package quipuembed_test

import (
	"context"
	"errors"
	"fmt"
	"runtime"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	quipuembed "github.com/limeflash/quipu-embed/go"
)

// short is a limit long enough to reach the model, also under the race detector.
const short = 200 * time.Millisecond

// settle is what work left behind is given to do what it must not.
const settle = 100 * time.Millisecond

var shortLearn = quipuembed.Limits{Learn: short, Recall: 10 * time.Second}

func wantContext(t *testing.T, err error, code quipuembed.Code, cause error) {
	t.Helper()
	wantCode(t, err, code)
	wantCause(t, err, cause)
}

func TestAContextThatIsDoneMeansNoStoreAndNoModel(t *testing.T) {
	cancelled, cancel := context.WithCancel(bg)
	cancel()
	expired, stop := context.WithDeadline(bg, time.Now().Add(-time.Second))
	defer stop()
	for _, c := range []struct {
		ctx   context.Context
		code  quipuembed.Code
		cause error
	}{
		{cancelled, quipuembed.CodeAborted, context.Canceled},
		{expired, quipuembed.CodeTimeout, context.DeadlineExceeded},
	} {
		store := hooked()
		store.load = func(context.Context, string) (*quipuembed.Record, error) {
			t.Error("the store was asked")
			return nil, errDown
		}
		f := newFixture(t, withStore(store))
		wantContext(t, f.user.Recall(c.ctx, "x").Err, c.code, c.cause)
		learned := f.user.Learn(c.ctx, quipuembed.LearnInput{Message: "x"})
		wantContext(t, learned.Err, c.code, c.cause)
		if learned.Changes == nil || learned.Refused == nil || len(f.model.Requests()) != 0 {
			t.Fatalf("learned %+v", learned)
		}
		count := counters(t, f.store, "reader")
		failed := "failed_" + string(c.code)
		if count["answers"] != 1 || count["learns"] != 1 || count[failed] != 2 {
			t.Fatalf("counters %v", count)
		}
	}
}

// stopDuringTheModel runs a Learn whose context ends while the model, which heeds it, thinks.
func stopDuringTheModel(
	t *testing.T, limits quipuembed.Limits, ctx context.Context, called chan context.Context,
	stop func(),
) (quipuembed.LearnResult, context.Context) {
	t.Helper()
	f := newFixture(t, withLimits(limits), withModel(
		func(ctx context.Context, _ quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
			called <- ctx
			<-ctx.Done()
			return quipuembed.ModelReply{}, ctx.Err()
		}))
	results := make(chan quipuembed.LearnResult, 1)
	go func() { results <- f.user.Learn(ctx, quipuembed.LearnInput{Message: "A book"}) }()
	seen := <-called
	stop()
	result := <-results
	wantNoNotes(t, f.store, "reader")
	return result, seen
}

func TestCancelledAndOutOfTimeWhileTheModelThinks(t *testing.T) {
	long := quipuembed.Limits{Learn: time.Minute, Recall: time.Minute}

	ctx, cancel := context.WithCancel(bg)
	result, seen := stopDuringTheModel(t, long, ctx, make(chan context.Context, 1), cancel)
	wantContext(t, result.Err, quipuembed.CodeAborted, context.Canceled)
	<-seen.Done()

	deadline, stop := context.WithTimeout(bg, short)
	defer stop()
	result, _ = stopDuringTheModel(t, long, deadline, make(chan context.Context, 1), func() {})
	wantContext(t, result.Err, quipuembed.CodeTimeout, context.DeadlineExceeded)

	result, seen = stopDuringTheModel(t, shortLearn, bg, make(chan context.Context, 1), func() {})
	wantContext(t, result.Err, quipuembed.CodeTimeout, context.DeadlineExceeded)
	<-seen.Done()
}

func TestTheStoreAndTheModelGetTheValuesOfTheCaller(t *testing.T) {
	type key struct{}
	var seen atomic.Int32
	look := func(ctx context.Context) {
		if ctx.Value(key{}) == "kept" {
			seen.Add(1)
		}
		if _, ok := ctx.Deadline(); !ok {
			t.Error("no deadline")
		}
	}
	store := hooked()
	store.load = func(ctx context.Context, user string) (*quipuembed.Record, error) {
		look(ctx)
		return store.Store.Load(ctx, user)
	}
	f := newFixture(t, withStore(store), withModel(
		func(ctx context.Context, _ quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
			look(ctx)
			return quipuembed.ModelReply{Text: answer()}, nil
		}))
	ctx := context.WithValue(bg, key{}, "kept")
	f.user.Recall(ctx, "x")
	f.user.Learn(ctx, quipuembed.LearnInput{Message: "x"})
	// Load of the recall, the two loads of the learn and the model.
	if seen.Load() != 4 {
		t.Fatalf("%d calls", seen.Load())
	}
}

func TestAnErrorWhileTheContextIsDoneHasItsCode(t *testing.T) {
	ctx, cancel := context.WithCancel(bg)
	defer cancel()
	store := hooked()
	store.load = func(context.Context, string) (*quipuembed.Record, error) {
		cancel()
		return nil, errDown
	}
	_, err := newFixture(t, withStore(store)).user.Notes.List(ctx)
	wantContext(t, err, quipuembed.CodeAborted, context.Canceled)
	wantCause(t, err, errDown)

	// A time limit of the store's own is its failure, not that of the caller.
	own := hooked()
	own.load = func(context.Context, string) (*quipuembed.Record, error) {
		return nil, context.DeadlineExceeded
	}
	_, err = newFixture(t, withStore(own)).user.Notes.List(bg)
	wantCode(t, err, quipuembed.CodeStore)
}

func TestWithACancelledContextEditsAndReadsAskNoStore(t *testing.T) {
	ctx, cancel := context.WithCancel(bg)
	cancel()
	store := hooked()
	saves := countSaves(store)
	store.load = func(context.Context, string) (*quipuembed.Record, error) {
		t.Error("loaded")
		return nil, nil
	}
	store.counts = func(context.Context, quipuembed.CountsQuery) ([]quipuembed.CounterRow, error) {
		t.Error("counted")
		return nil, nil
	}
	store.forget = func(context.Context, string) error { t.Error("forgot"); return nil }
	store.due = func(context.Context, time.Time, int) ([]string, error) {
		t.Error("asked what is due")
		return nil, nil
	}
	f := newFixture(t, withStore(store))
	_, listErr := f.user.Notes.List(ctx)
	_, exportErr := f.user.Notes.Export(ctx)
	_, enabledErr := f.user.Enabled(ctx)
	_, statsErr := f.user.Stats(ctx, ask("2026-01-01", "2026-01-01", ""))
	_, ownerErr := f.memory.Admin.Stats(ctx, ask("2026-01-01", "2026-01-01", ""))
	_, purgeErr := f.memory.Purge(ctx, 0)
	_, modelErr := f.user.Notes.Add(ctx, "Reads poetry", quipuembed.AddOptions{})
	for _, err := range []error{
		listErr, exportErr, enabledErr, statsErr, ownerErr, purgeErr, modelErr, f.user.Forget(ctx),
	} {
		wantContext(t, err, quipuembed.CodeAborted, context.Canceled)
	}
	_, err := f.user.Notes.Add(ctx, "Reads poetry", quipuembed.AddOptions{NoModel: true})
	wantContext(t, err, quipuembed.CodeAborted, context.Canceled)
	wantContext(t, f.user.Notes.Clear(ctx), quipuembed.CodeAborted, context.Canceled)
	wantContext(t, f.user.SetEnabled(ctx, false, quipuembed.EnabledOptions{}),
		quipuembed.CodeAborted, context.Canceled)
	_, err = f.user.Drop(ctx, []string{"c1"})
	wantContext(t, err, quipuembed.CodeAborted, context.Canceled)
	_, err = f.user.Undo(ctx, []int64{1})
	wantContext(t, err, quipuembed.CodeAborted, context.Canceled)
	if saves() != 0 || len(f.model.Requests()) != 0 {
		t.Fatalf("%d saves", saves())
	}
}

func TestAddStopsWhenTheCallerDoes(t *testing.T) {
	ctx, cancel := context.WithCancel(bg)
	release := make(chan struct{})
	defer close(release)
	store := hooked()
	saves := countSaves(store)
	f := newFixture(t, withStore(store), withModel(
		func(context.Context, quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
			cancel()
			<-release
			return quipuembed.ModelReply{}, errDown
		}))
	_, err := f.user.Notes.Add(ctx, "Reads poetry", quipuembed.AddOptions{})
	wantContext(t, err, quipuembed.CodeAborted, context.Canceled)
	wantNoNotes(t, store, "reader")
	if saves() != 1 {
		t.Fatalf("%d saves", saves())
	}
}

func TestAModelThatIgnoresTheContextDoesNotHoldLearnAndWritesNothing(t *testing.T) {
	store := hooked()
	saves := countSaves(store)
	held := newHeldModel()
	f := newFixture(t, withStore(store), withLimits(shortLearn),
		withModel(held.answering(answer(adds("Too late", "A book")))))
	began := time.Now()
	wantCode(t, learn(f.user, "A book").Err, quipuembed.CodeTimeout)
	if time.Since(began) > 5*time.Second {
		t.Fatal("held")
	}
	close(held.release)
	time.Sleep(settle)
	wantNoNotes(t, store, "reader")
	if saves() != 1 || counters(t, f.store, "reader")["failed_timeout"] != 1 {
		t.Fatalf("%d saves", saves())
	}
}

// A store that ignores the context answers late: before the model is asked, and after it, where
// only the check before Save stands in the way.
func TestAStoreThatIsLateLeavesNothingBehind(t *testing.T) {
	for name, late := range map[string]struct {
		load   int32
		models int
		saves  int
	}{"before the model": {1, 0, 0}, "before the save": {2, 1, 1}} {
		t.Run(name, func(t *testing.T) {
			release := make(chan struct{})
			var loads atomic.Int32
			store := hooked()
			saves := countSaves(store)
			store.load = func(ctx context.Context, user string) (*quipuembed.Record, error) {
				if loads.Add(1) == late.load {
					<-release
				}
				return store.Store.Load(ctx, user)
			}
			f := newFixture(t, withStore(store), withLimits(shortLearn),
				withScript(answer(adds("Too late", "A book"))))
			wantCode(t, learn(f.user, "A book").Err, quipuembed.CodeTimeout)
			close(release)
			time.Sleep(settle)
			wantNoNotes(t, store.Store, "reader")
			if saves() != late.saves || len(f.model.Requests()) != late.models {
				t.Fatalf("%d saves, %d requests", saves(), len(f.model.Requests()))
			}
		})
	}
}

// A call left behind may still count tokens and reads the list of people: neither may race with
// the caller.
func TestWorkLeftBehindDoesNotTouchWhatTheCallerHas(t *testing.T) {
	held := newHeldModel()
	f := newFixture(t, withLimits(shortLearn), withModel(held.answering(answer())))
	people := []quipuembed.Person{{ID: "u7", Name: "Ann"}}
	f.user.Learn(bg, quipuembed.LearnInput{Message: "A book", People: people})
	close(held.release)
	people[0].Name = "Боб"
	time.Sleep(settle)
}

type secretPanic struct{ text string }

func panics() { panic(secretPanic{"секрет из заметки"}) }

func wantPanic(t *testing.T, err error, code quipuembed.Code) {
	t.Helper()
	wantCode(t, err, code)
	if text := err.Error(); !strings.Contains(text, "secretPanic") || strings.Contains(text, "секрет") {
		t.Fatalf("error %q", text)
	}
}

func TestPanicsOfTheStoreAreRecovered(t *testing.T) {
	store := hooked()
	store.load = func(context.Context, string) (*quipuembed.Record, error) { panics(); return nil, nil }
	store.due = func(context.Context, time.Time, int) ([]string, error) { panics(); return nil, nil }
	store.counts = func(context.Context, quipuembed.CountsQuery) ([]quipuembed.CounterRow, error) {
		panics()
		return nil, nil
	}
	store.forget = func(context.Context, string) error { panics(); return nil }
	store.count = func(context.Context, string, string, map[string]int64) error { panics(); return nil }
	f := newFixture(t, withStore(store))
	wantPanic(t, f.user.Recall(bg, "x").Err, quipuembed.CodeStore)
	wantPanic(t, learn(f.user, "x").Err, quipuembed.CodeStore)
	_, err := f.user.Notes.List(bg)
	wantPanic(t, err, quipuembed.CodeStore)
	_, err = f.memory.Purge(bg, 0)
	wantPanic(t, err, quipuembed.CodeStore)
	_, err = f.user.Stats(bg, ask("2026-01-01", "2026-01-01", ""))
	wantPanic(t, err, quipuembed.CodeStore)
	wantPanic(t, f.user.Forget(bg), quipuembed.CodeStore)

	saving := hooked()
	saving.save = func(context.Context, string, string, int64, time.Time) (bool, error) {
		panics()
		return false, nil
	}
	poetry := newFixture(t, withStore(saving), withScript(answer(adds("Reads poetry", "A book"))))
	wantPanic(t, learn(poetry.user, "A book").Err, quipuembed.CodeStore)
	_, err = poetry.user.Notes.Add(bg, "Reads poetry", quipuembed.AddOptions{NoModel: true})
	wantPanic(t, err, quipuembed.CodeStore)
}

func TestPanicsOfTheModelAndTheRulesAreRecovered(t *testing.T) {
	f := newFixture(t, withModel(
		func(context.Context, quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
			panics()
			return quipuembed.ModelReply{}, nil
		}))
	wantPanic(t, learn(f.user, "x").Err, quipuembed.CodeModel)

	rules := newFixture(t, func(c *config) {
		c.RulesFor = func(string) quipuembed.Rules { panics(); return quipuembed.Rules{} }
	})
	wantPanic(t, learn(rules.user, "x").Err, quipuembed.CodeCore)
	_, err := rules.user.Notes.Add(bg, "x", quipuembed.AddOptions{})
	wantPanic(t, err, quipuembed.CodeCore)

	ended := newFixture(t, withModel(
		func(context.Context, quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
			runtime.Goexit()
			return quipuembed.ModelReply{}, nil
		}))
	wantCode(t, learn(ended.user, "x").Err, quipuembed.CodeCore)
}

func TestAPanicInAJobOrInBackground(t *testing.T) {
	store := hooked()
	var counted atomic.Int32
	store.count = func(context.Context, string, string, map[string]int64) error {
		counted.Add(1)
		panics()
		return nil
	}
	var waiting sync.WaitGroup
	f := newFixture(t, withStore(store), func(c *config) {
		c.Background = func(job func()) { waiting.Go(job) }
	})
	if result := f.user.Recall(bg, "x"); result.Err != nil {
		t.Fatal(result.Err)
	}
	waiting.Wait()

	// The job runs once, whether Background fails before or after it.
	for _, after := range []bool{false, true} {
		broken := newFixture(t, withStore(store), func(c *config) {
			c.Background = func(job func()) {
				if after {
					job()
				}
				panics()
			}
		})
		before := counted.Load()
		if result := broken.user.Recall(bg, "x"); result.Err != nil || counted.Load() != before+1 {
			t.Fatalf("error %v, %d runs", result.Err, counted.Load()-before)
		}
	}
}

func TestErrorsNeverHoldTheWords(t *testing.T) {
	f := newFixture(t, withScript("Секретный ответ модели"))
	_, err := f.user.Notes.Add(bg, "пароль qwerty123", quipuembed.AddOptions{})
	learned := learn(f.user, "Секретное сообщение")
	for _, text := range []string{fmt.Sprint(err), fmt.Sprint(learned.Err)} {
		if slices.ContainsFunc([]string{"Секрет", "qwerty"}, func(word string) bool {
			return strings.Contains(text, word)
		}) {
			t.Fatalf("error %q", text)
		}
	}
	if err == nil || learned.Err == nil || errors.Unwrap(err) != nil {
		t.Fatal("unexpected errors")
	}
}
