// Nothing comes back after Forget: docs/DESIGN.md, "Forget". With one Memory and with two over one
// store, as in two processes.
package quipuembed_test

import (
	"context"
	"fmt"
	"maps"
	"reflect"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	quipuembed "github.com/limeflash/quipu-embed/go"
	"github.com/limeflash/quipu-embed/go/embedtest"
)

// scene is one person seen from two sides: here the work is done, there everything is forgotten.
// at runs something once at a moment of the work: "model" while the model thinks, "first" before
// the first save, "note" before the first save over a revision.
type scene struct {
	t           *testing.T
	store       *embedtest.Store
	here, there *quipuembed.UserMemory

	mu     sync.Mutex
	moment string
	action func()
}

func newScene(t *testing.T, processes int) *scene {
	s := &scene{t: t, store: embedtest.NewStore()}
	watched := &hooks{Store: s.store}
	watched.save = func(
		ctx context.Context, user, data string, rev int64, purgeAt time.Time,
	) (bool, error) {
		s.reach("first")
		if rev != 0 {
			s.reach("note")
		}
		return s.store.Save(ctx, user, data, rev, purgeAt)
	}
	model := func(_ context.Context, request quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
		s.reach("model")
		text := `{"group":""}`
		if strings.Contains(request.User, "люблю") {
			text = answer(adds("Любит вестерны", "люблю вестерны"))
		}
		return quipuembed.ModelReply{Text: text, TokensIn: 5}, nil
	}
	s.here = newFixture(t, withStore(watched), withModel(model)).user
	s.there = s.here
	if processes == 2 {
		s.there = newFixture(t, withStore(s.store)).user
	}
	return s
}

func (s *scene) at(moment string, action func()) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.moment, s.action = moment, action
}

func (s *scene) reach(moment string) {
	s.mu.Lock()
	reached := moment == s.moment
	if reached {
		s.moment = ""
	}
	s.mu.Unlock()
	if reached {
		s.action()
	}
}

func (s *scene) wantReached() {
	s.t.Helper()
	if s.moment != "" {
		s.t.Fatalf("%q was not reached", s.moment)
	}
}

func (s *scene) wantTexts(want ...string) {
	s.t.Helper()
	got := texts(s.t, newFixture(s.t, withStore(s.store)).user)
	if !slices.Equal(got, want) {
		s.t.Fatalf("notes %q, want %q", got, want)
	}
}

// forget erases there; anew also begins a new record there.
func (s *scene) forget(anew bool) {
	check(s.t, s.there.Forget(bg))
	if anew {
		addByHand(s.t, s.there, "Новая заметка")
	}
}

// job is one call; it gives the error of what is not a Learn.
type job struct {
	name string
	run  func(t *testing.T, user *quipuembed.UserMemory) error
}

func jobs(t *testing.T) []job {
	learned := job{"learn", func(t *testing.T, user *quipuembed.UserMemory) error {
		result := user.Learn(bg, quipuembed.LearnInput{Message: "Я люблю вестерны", From: "c1"})
		if result.Err != nil {
			t.Fatal(result.Err)
		}
		if len(result.Changes) > 0 {
			return nil
		}
		if !reflect.DeepEqual(result, nothingChanged) {
			t.Fatalf("result %+v", result)
		}
		// An empty result is what the others say with an error.
		return &quipuembed.Error{Code: quipuembed.CodeStale}
	}}
	add := func(options quipuembed.AddOptions) func(*testing.T, *quipuembed.UserMemory) error {
		return func(_ *testing.T, user *quipuembed.UserMemory) error {
			_, err := user.Notes.Add(bg, "Держит кота", options)
			return err
		}
	}
	list := []job{learned, {"add", add(quipuembed.AddOptions{})},
		{"add without the model", add(quipuembed.AddOptions{NoModel: true})}}
	if !lacksImport(t) {
		list = append(list, job{"import", func(_ *testing.T, user *quipuembed.UserMemory) error {
			_, err := user.Notes.Import(bg, named("Читает стихи"), quipuembed.ImportOptions{})
			return err
		}})
	}
	return list
}

func asksTheModel(work job) bool { return work.name == "learn" || work.name == "add" }

func TestNothingComesBackAfterForget(t *testing.T) {
	for _, work := range jobs(t) {
		for _, processes := range []int{1, 2} {
			for _, known := range []bool{false, true} {
				for _, anew := range []bool{false, true} {
					for _, moment := range []string{"model", "note"} {
						if moment == "model" && !asksTheModel(work) {
							continue
						}
						name := fmt.Sprintf("%s/processes %d/known %t/anew %t/%s",
							work.name, processes, known, anew, moment)
						t.Run(name, func(t *testing.T) {
							s := newScene(t, processes)
							if known {
								addByHand(t, s.here, "Старая заметка")
							}
							s.at(moment, func() { s.forget(anew) })
							wantCode(t, work.run(t, s.here), quipuembed.CodeStale)
							s.wantReached()
							want := map[string]int64{}
							if anew {
								s.wantTexts("Новая заметка")
								want["edited"] = 1
							} else if savedData(t, s.store, "reader") != "" {
								t.Fatal("a record came back")
							}
							// What the work did is not counted.
							if got := counters(t, s.store, "reader"); !maps.Equal(got, want) {
								t.Fatalf("counters %v", got)
							}
						})
					}
				}
			}
		}
	}
}

func edits() map[string]func(*quipuembed.UserMemory) error {
	return map[string]func(*quipuembed.UserMemory) error{
		"clear": func(user *quipuembed.UserMemory) error { return user.Notes.Clear(bg) },
		"drop": func(user *quipuembed.UserMemory) error {
			_, err := user.Drop(bg, []string{"c1"})
			return err
		},
		"switch": func(user *quipuembed.UserMemory) error {
			return user.SetEnabled(bg, false, quipuembed.EnabledOptions{})
		},
		"switch and clear": func(user *quipuembed.UserMemory) error {
			return user.SetEnabled(bg, false, quipuembed.EnabledOptions{Clear: true})
		},
		"edit": func(user *quipuembed.UserMemory) error {
			_, err := user.Notes.Edit(bg, 1, "Держит двух котов", "")
			return err
		},
		"remove": func(user *quipuembed.UserMemory) error {
			_, err := user.Notes.Remove(bg, 1)
			return err
		},
		"undo": func(user *quipuembed.UserMemory) error {
			_, err := user.Undo(bg, []int64{1})
			return err
		},
	}
}

func TestAChangeByHandDoesNotGoOnInTheRecordMadeAfterForget(t *testing.T) {
	for name, edit := range edits() {
		for _, processes := range []int{1, 2} {
			for _, anew := range []bool{false, true} {
				t.Run(fmt.Sprintf("%s/processes %d/anew %t", name, processes, anew), func(t *testing.T) {
					s := newScene(t, processes)
					addByHand(t, s.here, "Держит кота")
					s.at("note", func() { s.forget(anew) })
					wantCode(t, edit(s.here), quipuembed.CodeStale)
					s.wantReached()
					if !anew {
						if savedData(t, s.store, "reader") != "" {
							t.Fatal("a record came back")
						}
						return
					}
					s.wantTexts("Новая заметка")
					if !state(t, s.store, "reader").On {
						t.Fatal("switched off")
					}
				})
			}
		}
	}
}

// Nothing was there and nothing was left: another process cannot know. "What remains".
func TestForgetBeforeTheVeryFirstSave(t *testing.T) {
	for _, work := range jobs(t) {
		t.Run(work.name, func(t *testing.T) {
			one := newScene(t, 1)
			one.at("first", func() { one.forget(false) })
			wantCode(t, work.run(t, one.here), quipuembed.CodeStale)
			one.wantTexts()
			if got := counters(t, one.store, "reader"); len(got) != 0 {
				t.Fatalf("counters %v", got)
			}

			two := newScene(t, 2)
			two.at("first", func() { two.forget(false) })
			check(t, work.run(t, two.here))
			if notes := state(t, two.store, "reader").Notes; len(notes) != 1 {
				t.Fatalf("the gap is not as described: notes %v", notes)
			}
		})
	}
}

func TestARecordBegunByTheCoreIsKnownFromOneMadeAfterForget(t *testing.T) {
	const old = `{"v":1,"on":true,"epoch":1,"next":1,"nextChange":1,"notes":[],"log":[],"forgotten":[]}`
	for _, work := range jobs(t) {
		t.Run(work.name, func(t *testing.T) {
			s := newScene(t, 2)
			must(s.store.Save(bg, "reader", old, 0, time.Time{}))(t)
			s.at("note", func() { s.forget(true) })
			wantCode(t, work.run(t, s.here), quipuembed.CodeStale)
			s.wantTexts("Новая заметка")
		})
	}
}

func TestWhatAnotherDeviceWritesIsMerged(t *testing.T) {
	for _, work := range jobs(t) {
		for _, known := range []bool{false, true} {
			for _, moment := range []string{"first", "note"} {
				t.Run(fmt.Sprintf("%s/known %t/%s", work.name, known, moment), func(t *testing.T) {
					s, want := newScene(t, 2), 2
					if known {
						addByHand(t, s.here, "Старая заметка")
						want++
					}
					s.at(moment, func() { addByHand(t, s.there, "С другого устройства") })
					check(t, work.run(t, s.here))
					if notes := state(t, s.store, "reader").Notes; len(notes) != want {
						t.Fatalf("notes %v", notes)
					}
				})
			}
		}
	}
}

func TestAnEditMergesWithADropAndASwitch(t *testing.T) {
	for _, name := range []string{"drop", "switch"} {
		s := newScene(t, 2)
		addByHand(t, s.here, "Держит кота")
		s.at("note", func() { check(t, edits()[name](s.there)) })
		check(t, edits()["edit"](s.here))
		s.wantTexts("Держит двух котов")
	}
}

func TestANoteSentToTheModelIsNotWrittenAfterAClearADropOrASwitch(t *testing.T) {
	for _, name := range []string{"clear", "drop", "switch"} {
		for _, processes := range []int{1, 2} {
			for _, known := range []bool{false, true} {
				t.Run(fmt.Sprintf("%s/processes %d/known %t", name, processes, known), func(t *testing.T) {
					s := newScene(t, processes)
					if known {
						check(t, s.here.SetEnabled(bg, true, quipuembed.EnabledOptions{}))
					}
					s.at("model", func() { check(t, edits()[name](s.there)) })
					_, err := s.here.Notes.Add(bg, "Держит кота", quipuembed.AddOptions{})
					wantCode(t, err, quipuembed.CodeStale)
					s.wantTexts()
					// The person is still there, and the model was paid for.
					if got := counters(t, s.store, "reader")["tokensIn"]; got != 5 {
						t.Fatalf("%d tokens", got)
					}
				})
			}
		}
	}
}

func TestTwoFirstMessagesAtOnceAreBothKept(t *testing.T) {
	for range 20 {
		s := newScene(t, 2)
		var waiting sync.WaitGroup
		var failed [2]error
		waiting.Go(func() { _, failed[0] = s.here.Notes.Add(bg, "Держит кота", quipuembed.AddOptions{}) })
		waiting.Go(func() {
			_, failed[1] = s.there.Notes.Add(bg, "Ходит в горы", quipuembed.AddOptions{NoModel: true})
		})
		waiting.Wait()
		check(t, failed[0])
		check(t, failed[1])
		if made := state(t, s.store, "reader"); len(made.Notes) != 2 || made.Epoch < 1<<32 {
			t.Fatalf("record %+v", made)
		}
	}
}

// For the race detector: whatever the order, nothing learned before a Forget is there after it.
func TestForgetBesideManyLearns(t *testing.T) {
	s := newScene(t, 1)
	for range 10 {
		var waiting sync.WaitGroup
		for range 4 {
			waiting.Go(func() {
				s.here.Learn(bg, quipuembed.LearnInput{Message: "Я люблю вестерны"})
			})
		}
		waiting.Go(func() { _ = s.here.Forget(bg) })
		waiting.Wait()
		check(t, s.here.Forget(bg))
		if savedData(t, s.store, "reader") != "" {
			t.Fatal("a record came back")
		}
	}
}

func TestEachRecordBeginsALifeOfItsOwn(t *testing.T) {
	s := newScene(t, 1)
	lives := map[int64]bool{}
	for range 20 {
		check(t, s.here.SetEnabled(bg, true, quipuembed.EnabledOptions{}))
		life := state(t, s.store, "reader").Epoch
		if life <= 1<<32 || life >= 1<<53 {
			t.Fatalf("life %d", life)
		}
		lives[life] = true
		check(t, s.here.Forget(bg))
	}
	if len(lives) != 20 {
		t.Fatalf("%d lives", len(lives))
	}
}

func TestAForgetThatFailsIsAnErrorAndWhatRanHasStopped(t *testing.T) {
	store := hooked()
	store.forget = func(context.Context, string) error { return errDown }
	var user *quipuembed.UserMemory
	user = newFixture(t, withStore(store), withModel(
		func(context.Context, quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
			wantCode(t, user.Forget(bg), quipuembed.CodeStore)
			return quipuembed.ModelReply{Text: answer(adds("Reads poetry", "I read poetry"))}, nil
		})).user
	if result := learn(user, "I read poetry"); !reflect.DeepEqual(result, nothingChanged) {
		t.Fatalf("result %+v", result)
	}
	wantNoNotes(t, store, "reader")
}

func TestARecallThatBeganBeforeForgetCountsNothing(t *testing.T) {
	store := hooked()
	f := newFixture(t, withStore(store))
	addByHand(t, f.user, "Держит кота")
	f.clock.Advance(3 * day)
	store.load = func(ctx context.Context, user string) (*quipuembed.Record, error) {
		store.load = nil
		found, err := store.Store.Load(ctx, user)
		check(t, f.user.Forget(bg))
		return found, err
	}
	if result := f.user.Recall(bg, "Кто у меня живёт?"); result.Err != nil || result.Block == "" {
		t.Fatalf("result %+v", result)
	}
	if got := counters(t, store, "reader"); savedData(t, store, "reader") != "" || len(got) != 0 {
		t.Fatalf("counters %v", got)
	}
}

func TestAPurgeThatMeetsAForgetHasNotFailed(t *testing.T) {
	store := hooked()
	f := newFixture(t, withStore(store))
	addByHand(t, f.user, "Держит кота")
	f.clock.Advance(3 * day)
	store.save = func(
		ctx context.Context, user, data string, rev int64, purgeAt time.Time,
	) (bool, error) {
		store.save = nil
		check(t, f.user.Forget(bg))
		return store.Store.Save(ctx, user, data, rev, purgeAt)
	}
	if got := must(f.memory.Purge(bg, 0))(t); got != (quipuembed.PurgeResult{}) {
		t.Fatalf("result %+v", got)
	}
	if savedData(t, store, "reader") != "" {
		t.Fatal("a record came back")
	}
}

func TestTheTokensOfANoteCountWhenItCannotBeSaved(t *testing.T) {
	store := hooked()
	f := newFixture(t, withStore(store),
		withReplies(embedtest.Reply{Text: `{"group":""}`, TokensIn: 5, TokensOut: 2}))
	check(t, f.user.SetEnabled(bg, true, quipuembed.EnabledOptions{}))
	store.save = func(context.Context, string, string, int64, time.Time) (bool, error) {
		return false, errDown
	}
	_, err := f.user.Notes.Add(bg, "Держит кота", quipuembed.AddOptions{})
	wantCode(t, err, quipuembed.CodeStore)
	got := counters(t, store, "reader")
	if got["tokensIn"] != 5 || got["tokensOut"] != 2 || got["edited"] != 0 {
		t.Fatalf("counters %v", got)
	}
}
