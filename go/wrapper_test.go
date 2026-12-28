// What the person does by hand, and New itself.
package quipuembed_test

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"reflect"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	quipuembed "github.com/limeflash/quipu-embed/go"
	"github.com/limeflash/quipu-embed/go/embedtest"
)

var bg = context.Background()

var tasteRules = quipuembed.Rules{
	Groups:   []quipuembed.Group{{ID: "taste", About: "films and books"}},
	Fallback: "taste",
}

func TestUserIDMustNotBeEmpty(t *testing.T) {
	f := newFixture(t)
	for _, id := range []string{"", " ", "\t\n"} {
		_, err := f.memory.ForUser(id)
		wantCode(t, err, quipuembed.CodeInput)
	}
}

func TestNewRefusesMissingPartsAndNegativeLimits(t *testing.T) {
	model := embedtest.NewModel().Ask
	store := embedtest.NewStore()
	wasm := []byte{0}
	for name, options := range map[string]quipuembed.Options{
		"no wasm":  {Store: store, Model: model},
		"no store": {Wasm: wasm, Model: model},
		"no model": {Wasm: wasm, Store: store},
		"notes":    {Wasm: wasm, Store: store, Model: model, Limits: quipuembed.Limits{Notes: -1}},
		"text":     {Wasm: wasm, Store: store, Model: model, Limits: quipuembed.Limits{Text: -1}},
		"block":    {Wasm: wasm, Store: store, Model: model, Limits: quipuembed.Limits{Block: -1}},
		"learn":    {Wasm: wasm, Store: store, Model: model, Limits: quipuembed.Limits{Learn: -1}},
		"recall":   {Wasm: wasm, Store: store, Model: model, Limits: quipuembed.Limits{Recall: -1}},
	} {
		t.Run(name, func(t *testing.T) {
			_, err := quipuembed.New(options)
			wantCode(t, err, quipuembed.CodeInput)
		})
	}
}

func TestCodeOf(t *testing.T) {
	ours := &quipuembed.Error{Code: quipuembed.CodeStore, Detail: "why", Err: errDown}
	if quipuembed.CodeOf(nil) != "" || quipuembed.CodeOf(errDown) != quipuembed.CodeCore ||
		quipuembed.CodeOf(errors.Join(errors.New("x"), ours)) != quipuembed.CodeStore {
		t.Fatal("wrong codes")
	}
	if ours.Error() != "quipuembed: store (why): down" || !errors.Is(ours, errDown) {
		t.Fatalf("error %q", ours.Error())
	}
}

func TestAddEditRemoveAndList(t *testing.T) {
	f := newFixture(t)
	if list := must(f.user.Notes.List(bg))(t); list == nil || len(list) != 0 {
		t.Fatalf("list %v", list)
	}
	if exported := must(f.user.Notes.Export(bg))(t); exported != nil {
		t.Fatalf("export %s", exported)
	}
	added := must(f.user.Notes.Add(bg, "Читает фантастику", quipuembed.AddOptions{}))(t)
	if len(added) != 1 || added[0].Do != "add" || added[0].By != "user" {
		t.Fatalf("added %+v", added)
	}
	must(f.user.Notes.Edit(bg, 1, "Читает только фантастику", ""))(t)
	note := must(f.user.Notes.List(bg))(t)[0]
	if note.Text != "Читает только фантастику" || note.Before != nil || note.Source != "user" ||
		note.Created != start.UnixMilli() {
		t.Fatalf("note %+v", note)
	}
	must(f.user.Notes.Remove(bg, 1))(t)
	var exported saved
	check(t, json.Unmarshal(must(f.user.Notes.Export(bg))(t), &exported))
	if len(exported.Notes) != 0 {
		t.Fatalf("notes %v", exported.Notes)
	}
	_, err := f.user.Notes.Remove(bg, 9)
	wantCode(t, err, quipuembed.CodeID)
	_, err = f.user.Notes.Edit(bg, -1, "x", "")
	wantCode(t, err, quipuembed.CodeInput)
	count := counters(t, f.store, "reader")
	if _, model := count["added"]; count["edited"] != 3 || model {
		t.Fatalf("counters %v", count)
	}
}

func TestEditKeepsOrChangesTheGroup(t *testing.T) {
	f := newFixture(t, func(c *config) {
		c.Rules = quipuembed.Rules{Groups: []quipuembed.Group{
			{ID: "taste", About: "films"}, {ID: "home", About: "home"},
		}, Fallback: "taste"}
	}, withScript(`{"group":"home"}`))
	must(f.user.Notes.Add(bg, "Держит кота", quipuembed.AddOptions{}))(t)
	must(f.user.Notes.Edit(bg, 1, "Держит двух котов", ""))(t)
	kept := must(f.user.Notes.List(bg))(t)[0].Group
	must(f.user.Notes.Edit(bg, 1, "Держит двух котов", "taste"))(t)
	if moved := must(f.user.Notes.List(bg))(t)[0].Group; kept != "home" || moved != "taste" {
		t.Fatalf("groups %q then %q", kept, moved)
	}
}

func TestCountersTellTheModelFromTheHand(t *testing.T) {
	f := newFixture(t, withScript(
		answer(adds("Reads poetry", "I read poetry"), adds("Has a server", "I have a server")),
		answer(change{"do": "replace", "id": 1, "text": "Reads prose", "quote": "Prose now"},
			change{"do": "remove", "id": 2, "quote": "the server is gone"}),
	))
	learn(f.user, "I read poetry and I have a server.")
	second := learn(f.user, "Prose now, and the server is gone.")
	undone := must(f.user.Undo(bg, numbers(second.Changes)))(t)
	if len(undone.Undone) != 2 || len(undone.Refused) != 0 {
		t.Fatalf("undo %+v", undone)
	}
	byHand := addByHand(t, f.user, "Watches films")
	must(f.user.Undo(bg, numbers(byHand)))(t)
	count := counters(t, f.store, "reader")
	got := []int64{count["added"], count["replaced"], count["removed"], count["undone"], count["edited"]}
	if !slices.Equal(got, []int64{2, 1, 1, 2, 2}) {
		t.Fatalf("counters %v", count)
	}
}

func TestAddTakesTheGroupAndTheTokensFromTheModel(t *testing.T) {
	f := newFixture(t, func(c *config) { c.Rules = tasteRules },
		withReplies(embedtest.Reply{Text: `{"group":"taste","person":"u7"}`, TokensIn: 5, TokensOut: 2}))
	people := []quipuembed.Person{{ID: "u7", Name: "Ann"}}
	changes := must(f.user.Notes.Add(bg, "Loves westerns", quipuembed.AddOptions{People: people}))(t)
	note := must(f.user.Notes.List(bg))(t)[0]
	if changes[0].Group != "taste" || note.Person != "u7" {
		t.Fatalf("note %+v", note)
	}
	request := f.model.Requests()[0]
	if request.UserID != "reader" || !strings.Contains(request.User, "Loves westerns") {
		t.Fatalf("request %+v", request)
	}
	count := counters(t, f.store, "reader")
	if count["tokensIn"] != 5 || count["tokensOut"] != 2 {
		t.Fatalf("counters %v", count)
	}
}

func TestAddWithoutTheModel(t *testing.T) {
	f := newFixture(t, func(c *config) { c.Rules = tasteRules })
	changes := addByHand(t, f.user, "Loves westerns")
	if changes[0].Group != "taste" || len(f.model.Requests()) != 0 {
		t.Fatalf("changes %+v, %d requests", changes, len(f.model.Requests()))
	}
	_, err := f.user.Notes.Add(bg, "password abc123", quipuembed.AddOptions{NoModel: true})
	wantCode(t, err, quipuembed.CodeSecret)
}

// As the description of NoModel says; an import would not bring it back.
func TestARemovedNoteAddedAgainIsBack(t *testing.T) {
	f := newFixture(t)
	first := addByHand(t, f.user, "Любит вестерны")[0]
	must(f.user.Notes.Remove(bg, first.ID))(t)
	again := addByHand(t, f.user, "Любит вестерны")[0]
	if again.ID == first.ID || len(texts(t, f.user)) != 1 {
		t.Fatalf("first %+v, again %+v", first, again)
	}
}

func TestTheModelGetsTheEndOfALongReplyBefore(t *testing.T) {
	if os.Getenv("QUIPU_EMBED_WASM") != "" {
		t.Skip("an earlier core uses all of it")
	}
	f := newFixture(t, withScript(answer()))
	end := strings.Repeat("ё", 1981) + "Включить детектив?"
	f.user.Learn(bg, quipuembed.LearnInput{
		Message: "Да", Before: "Начало." + strings.Repeat("🎬", 5000) + end,
	})
	if user := f.model.Requests()[0].User; !strings.Contains(user, "<assistant>\n🎬"+end+"\n</assistant>") {
		t.Fatalf("the request has %d bytes", len(user))
	}
}

func TestAddGoesOnWhenTheModelFailsOrIsSlow(t *testing.T) {
	release := make(chan struct{})
	defer close(release)
	models := map[string]quipuembed.Model{
		"hangs": func(context.Context, quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
			<-release
			return quipuembed.ModelReply{}, errDown
		},
		"fails": func(context.Context, quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
			return quipuembed.ModelReply{}, errDown
		},
		"panics": func(context.Context, quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
			panic("down")
		},
		"says nothing": func(context.Context, quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
			return quipuembed.ModelReply{}, nil
		},
		// The reply to sort that the core cannot read.
		"gibberish": func(context.Context, quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
			return quipuembed.ModelReply{Text: "gibberish"}, nil
		},
	}
	for name, model := range models {
		t.Run(name, func(t *testing.T) {
			f := newFixture(t, withModel(model), func(c *config) {
				c.Rules = tasteRules
				c.Limits.Learn = 50 * time.Millisecond
			})
			changes := must(f.user.Notes.Add(bg, "Loves westerns", quipuembed.AddOptions{}))(t)
			if changes[0].Text != "Loves westerns" || changes[0].Group != "taste" {
				t.Fatalf("changes %+v", changes)
			}
		})
	}
}

func TestARefusedNoteIsNotSentToTheModel(t *testing.T) {
	f := newFixture(t)
	for _, text := range []string{"password abc123", "пароль qwerty123"} {
		_, err := f.user.Notes.Add(bg, text, quipuembed.AddOptions{})
		wantCode(t, err, quipuembed.CodeSecret)
	}
	if len(f.model.Requests()) != 0 || savedData(t, f.store, "reader") != "" {
		t.Fatal("the note reached the model or the store")
	}
}

func TestRulesMayDependOnThePerson(t *testing.T) {
	f := newFixture(t, func(c *config) {
		c.Rules = quipuembed.Rules{Fallback: "nobody's"}
		c.RulesFor = func(user string) quipuembed.Rules {
			return quipuembed.Rules{Fallback: "group of " + user}
		}
	})
	changes := addByHand(t, f.user, "Loves westerns")
	if changes[0].Group != "group of reader" {
		t.Fatalf("group %q", changes[0].Group)
	}
}

func TestSwitchingOffWithClearIsOneSave(t *testing.T) {
	store := hooked()
	saves := countSaves(store)
	f := newFixture(t, withStore(store))
	addByHand(t, f.user, "Loves westerns")
	addByHand(t, f.user, "Reads poetry")
	before := saves()
	check(t, f.user.SetEnabled(bg, false, quipuembed.EnabledOptions{Clear: true}))
	on := must(f.user.Enabled(bg))(t)
	if saves()-before != 1 || on || len(texts(t, f.user)) != 0 {
		t.Fatalf("%d saves, on %v", saves()-before, on)
	}
	count := counters(t, f.store, "reader")
	if count["turnedOff"] != 1 || count["edited"] != 4 {
		t.Fatalf("counters %v", count)
	}
}

func TestClearWithoutARecordStillSavesTheChoice(t *testing.T) {
	f := newFixture(t)
	check(t, f.user.SetEnabled(bg, false, quipuembed.EnabledOptions{Clear: true}))
	if state(t, f.store, "reader").On {
		t.Fatal("still on")
	}
}

func TestClearCountsTheNotes(t *testing.T) {
	f := newFixture(t)
	check(t, f.user.Notes.Clear(bg))
	if count := counters(t, f.store, "reader"); len(count) != 0 {
		t.Fatalf("counters %v", count)
	}
	addByHand(t, f.user, "Reads poetry")
	addByHand(t, f.user, "Watches films")
	check(t, f.user.Notes.Clear(bg))
	if count := counters(t, f.store, "reader"); count["edited"] != 4 {
		t.Fatalf("counters %v", count)
	}
}

func TestOnlyARealSwitchIsCounted(t *testing.T) {
	f := newFixture(t)
	if !must(f.user.Enabled(bg))(t) {
		t.Fatal("off at first")
	}
	for _, on := range []bool{true, false, false, true} {
		check(t, f.user.SetEnabled(bg, on, quipuembed.EnabledOptions{}))
	}
	count := counters(t, f.store, "reader")
	if count["turnedOn"] != 1 || count["turnedOff"] != 1 {
		t.Fatalf("counters %v", count)
	}
}

func TestDropRemovesAndSavesEvenWithNoNote(t *testing.T) {
	store := hooked()
	saves := countSaves(store)
	f := newFixture(t, withStore(store), withScript(answer(adds("Reads poetry", "I read poetry"))))
	f.user.Learn(bg, quipuembed.LearnInput{Message: "I read poetry", From: "c1"})
	before := saves()
	if dropped := must(f.user.Drop(bg, nil))(t); dropped == nil || len(dropped) != 0 || saves() != before {
		t.Fatalf("dropped %v", dropped)
	}
	if dropped := must(f.user.Drop(bg, []string{"c2", ""}))(t); dropped == nil || len(dropped) != 0 {
		t.Fatalf("dropped %v", dropped)
	}
	if saves() != before+1 {
		t.Fatal("not saved")
	}
	dropped := must(f.user.Drop(bg, []string{"c1"}))(t)
	if len(dropped) != 1 || dropped[0].Text != "Reads poetry" || len(texts(t, f.user)) != 0 {
		t.Fatalf("dropped %v", dropped)
	}
	// Notes written by hand have no conversation, and an empty id drops none of them.
	addByHand(t, f.user, "Читает стихи")
	if dropped := must(f.user.Drop(bg, []string{""}))(t); len(dropped) != 0 || len(texts(t, f.user)) != 1 {
		t.Fatalf("dropped %v", dropped)
	}
}

func TestUndoOfNothingDoesNotTouchTheStore(t *testing.T) {
	store := hooked()
	store.load = func(context.Context, string) (*quipuembed.Record, error) {
		t.Error("loaded")
		return nil, errDown
	}
	f := newFixture(t, withStore(store))
	result := must(f.user.Undo(bg, nil))(t)
	if result.Undone == nil || result.Refused == nil || len(result.Undone)+len(result.Refused) != 0 {
		t.Fatalf("result %+v", result)
	}
}

func TestAnUndoThatUndoesNothingSavesNothing(t *testing.T) {
	f := newFixture(t)
	result := must(f.user.Undo(bg, []int64{7}))(t)
	want := []quipuembed.UndoRefusal{{N: 7, Reason: quipuembed.CodeGone}}
	if result.Undone == nil || len(result.Undone) != 0 || !reflect.DeepEqual(result.Refused, want) {
		t.Fatalf("result %+v", result)
	}
	if savedData(t, f.store, "reader") != "" {
		t.Fatal("saved")
	}
}

func TestAChangeByHandIsTriedThreeTimes(t *testing.T) {
	store := hooked()
	f := newFixture(t, withStore(store))
	check(t, f.user.SetEnabled(bg, true, quipuembed.EnabledOptions{}))
	saves := 0
	store.save = func(context.Context, string, string, int64, time.Time) (bool, error) {
		saves++
		return false, nil
	}
	_, err := f.user.Notes.Add(bg, "Loves westerns", quipuembed.AddOptions{NoModel: true})
	wantCode(t, err, quipuembed.CodeConflict)
	if saves != 3 {
		t.Fatalf("%d saves", saves)
	}
	wantCode(t, f.user.SetEnabled(bg, false, quipuembed.EnabledOptions{}), quipuembed.CodeConflict)
}

func TestAChangeByHandStartsAgainFromWhatSomeoneElseWrote(t *testing.T) {
	store := hooked()
	other := newFixture(t, withStore(store.Store))
	var once sync.Once
	store.save = func(
		ctx context.Context, user, data string, rev int64, purgeAt time.Time,
	) (bool, error) {
		once.Do(func() { addByHand(t, other.user, "Watches films") })
		return store.Store.Save(ctx, user, data, rev, purgeAt)
	}
	f := newFixture(t, withStore(store))
	addByHand(t, f.user, "Reads poetry")
	if got := texts(t, f.user); !slices.Equal(got, []string{"Watches films", "Reads poetry"}) {
		t.Fatalf("notes %v", got)
	}
}

func TestStatisticsNeverBreakAnOperation(t *testing.T) {
	store := hooked()
	store.count = func(context.Context, string, string, map[string]int64) error { return errDown }
	f := newFixture(t, withStore(store))
	if len(addByHand(t, f.user, "Reads poetry")) != 1 {
		t.Fatal("not added")
	}

	hanging := hooked()
	hanging.count = func(ctx context.Context, _, _ string, _ map[string]int64) error {
		<-ctx.Done()
		return ctx.Err()
	}
	var jobs []func()
	later := newFixture(t, withStore(hanging), func(c *config) {
		c.Background = func(job func()) { jobs = append(jobs, job) }
	})
	if result := later.user.Recall(bg, "x"); result.Err != nil {
		t.Fatal(result.Err)
	}
	if len(jobs) != 1 {
		t.Fatalf("%d jobs", len(jobs))
	}
}

func TestAJobHasItsOwnTimeAndTheValuesOfTheCall(t *testing.T) {
	type key struct{}
	store := hooked()
	var left time.Duration
	var value any
	var jobErr error
	store.count = func(ctx context.Context, _, _ string, _ map[string]int64) error {
		deadline, _ := ctx.Deadline()
		left, value, jobErr = time.Until(deadline), ctx.Value(key{}), ctx.Err()
		return nil
	}
	var jobs []func()
	f := newFixture(t, withStore(store), func(c *config) {
		c.Background = func(job func()) { jobs = append(jobs, job) }
	})
	ctx, cancel := context.WithCancel(context.WithValue(bg, key{}, "kept"))
	f.user.Recall(ctx, "x")
	cancel()
	jobs[0]()
	if jobErr != nil || value != "kept" || left < 4*time.Second || left > 5*time.Second {
		t.Fatalf("error %v, value %v, left %v", jobErr, value, left)
	}
}

func TestForgetRemovesTheRecordAndTheCounters(t *testing.T) {
	f := newFixture(t)
	addByHand(t, f.user, "Reads poetry")
	check(t, f.user.Forget(bg))
	if savedData(t, f.store, "reader") != "" || len(counters(t, f.store, "reader")) != 0 {
		t.Fatal("something is left")
	}
}

// What follows goes through New, as an app does.
func TestNewRunsTheRealCoreAndClose(t *testing.T) {
	memory := must(quipuembed.New(quipuembed.Options{
		Wasm: quipuembed.WasmBytes(t), Store: embedtest.NewStore(),
		Model: embedtest.NewModel(embedtest.Reply{Text: dislike}).Ask,
	}))(t)
	user := must(memory.ForUser("reader"))(t)
	learned := learn(user, "Кстати, я не люблю ужасы.")
	if learned.Err != nil || len(learned.Changes) != 1 {
		t.Fatalf("learned %+v", learned)
	}
	check(t, memory.Close())
	check(t, memory.Close())
	wantCode(t, user.Recall(bg, "Кино").Err, quipuembed.CodeCore)
	wantCode(t, learn(user, "Кино").Err, quipuembed.CodeCore)
	_, err := user.Notes.List(bg)
	wantCode(t, err, quipuembed.CodeCore)
	if asked := memory.Asks(bg, "Запомни: я читаю"); asked != quipuembed.AskedNothing {
		t.Fatalf("asked %q", asked)
	}
}
