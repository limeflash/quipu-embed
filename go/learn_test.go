package quipuembed_test

import (
	"context"
	"reflect"
	"regexp"
	"slices"
	"strings"
	"testing"
	"time"

	quipuembed "github.com/limeflash/quipu-embed/go"
	"github.com/limeflash/quipu-embed/go/embedtest"
)

var dislike = answer(change{
	"do": "add", "text": "Не любит фильмы ужасов", "group": "taste", "quote": "я не люблю ужасы",
})

var nothingChanged = quipuembed.LearnResult{
	Changes: []quipuembed.Change{}, Refused: []quipuembed.Refusal{},
}

// heldModel answers only when the test says so.
type heldModel struct{ called, release chan struct{} }

func newHeldModel() heldModel {
	return heldModel{make(chan struct{}, 8), make(chan struct{})}
}

func (h heldModel) answering(text string) quipuembed.Model {
	return func(context.Context, quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
		h.called <- struct{}{}
		<-h.release
		return quipuembed.ModelReply{Text: text}, nil
	}
}

// learning starts a Learn and waits until the model is asked.
func learning(h heldModel, user *quipuembed.UserMemory, input quipuembed.LearnInput) <-chan quipuembed.LearnResult {
	results := make(chan quipuembed.LearnResult, 1)
	go func() { results <- user.Learn(context.Background(), input) }()
	<-h.called
	return results
}

func TestTheModelGetsTheSchemaOfItsReply(t *testing.T) {
	f := newFixture(t, func(c *config) { c.Rules = tasteRules })
	f.user.Learn(bg, quipuembed.LearnInput{Message: "Кстати, я не люблю ужасы."})
	must(f.user.Notes.Add(bg, "Любит вестерны", quipuembed.AddOptions{}))(t)
	version := must(f.memory.Version(bg))(t).Version
	older := version == "" || regexp.MustCompile(`^0\.[0-3]\.`).MatchString(version)
	for i, first := range []string{`{"said":`, `{"group":`} {
		schema := f.model.Requests()[i].Schema
		if older != (schema == "") || !older && !strings.Contains(schema, `"properties":`+first) {
			t.Fatalf("schema of a core %q: %q", version, schema)
		}
	}
}

func TestLearnSavesAndReports(t *testing.T) {
	f := newFixture(t, withReplies(embedtest.Reply{Text: dislike, TokensIn: 30, TokensOut: 7}),
		func(c *config) { c.Rules = tasteRules })
	result := f.user.Learn(bg, quipuembed.LearnInput{
		Message: "Кстати, я не люблю ужасы.", Before: "Что посмотреть?", From: "c1",
		People: []quipuembed.Person{{ID: "u7", Name: "Аня"}},
	})
	if result.Err != nil || len(result.Changes) != 1 || result.Refused == nil || len(result.Refused) != 0 {
		t.Fatalf("result %+v", result)
	}
	if made := result.Changes[0]; made.Do != "add" || made.By != "model" || made.Group != "taste" {
		t.Fatalf("change %+v", made)
	}
	request := f.model.Requests()[0]
	for _, part := range []string{"Что посмотреть?", "Аня", "я не люблю ужасы"} {
		if !strings.Contains(request.User, part) {
			t.Fatalf("no %q in %q", part, request.User)
		}
	}
	if request.UserID != "reader" || !strings.Contains(request.System, "films and books") {
		t.Fatalf("request %+v", request)
	}
	note := state(t, f.store, "reader").Notes[0]
	if note.From != "c1" || note.Quote != "Кстати, я не люблю ужасы." {
		t.Fatalf("note %+v", note)
	}
	count := counters(t, f.store, "reader")
	if count["learns"] != 1 || count["added"] != 1 || count["tokensIn"] != 30 || count["tokensOut"] != 7 {
		t.Fatalf("counters %v", count)
	}
	if due := must(f.store.Due(bg, start.Add(1000*day), 5))(t); !slices.Equal(due, []string{"reader"}) {
		t.Fatalf("due %v", due)
	}
}

func TestNothingChangedNothingSavedButAnEmptyRecordOnce(t *testing.T) {
	store := hooked()
	saves := countSaves(store)
	f := newFixture(t, withStore(store))
	for range 2 {
		if result := learn(f.user, "A film"); !reflect.DeepEqual(result, nothingChanged) {
			t.Fatalf("result %+v", result)
		}
	}
	wantNoNotes(t, store, "reader")
	if due := must(store.Due(bg, start.Add(1000*day), 5))(t); saves() != 1 || len(due) != 0 {
		t.Fatalf("%d saves, due %v", saves(), due)
	}
}

func TestOldLogEntriesAreReasonEnoughToSave(t *testing.T) {
	f := newFixture(t, withScript(answer(adds("Reads poetry", "I read poetry"))))
	learn(f.user, "I read poetry")
	f.clock.Advance(2 * day)
	learn(f.user, "Hello")
	if log := state(t, f.store, "reader").Log; len(log) != 0 {
		t.Fatalf("log %s", log)
	}
}

func TestSwitchedOffTheModelIsNotAsked(t *testing.T) {
	f := newFixture(t)
	check(t, f.user.SetEnabled(bg, false, quipuembed.EnabledOptions{}))
	result := learn(f.user, "Запомни: я читаю фантастику")
	want := nothingChanged
	want.Asked = quipuembed.AskedRemember
	if !reflect.DeepEqual(result, want) || len(f.model.Requests()) != 0 {
		t.Fatalf("result %+v", result)
	}
}

func TestTwoLearnsAtOnceKeepBothNotes(t *testing.T) {
	arrived, release := make(chan struct{}, 2), make(chan struct{})
	f := newFixture(t, withModel(
		func(_ context.Context, request quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
			arrived <- struct{}{}
			<-release
			word := "Книга"
			if strings.Contains(request.User, "Кино") {
				word = "Кино"
			}
			return quipuembed.ModelReply{Text: answer(adds(word, word))}, nil
		}))
	results := make(chan quipuembed.LearnResult, 2)
	for _, message := range []string{"Книга", "Кино"} {
		go func() { results <- learn(f.user, message) }()
	}
	<-arrived
	<-arrived
	close(release)
	for range 2 {
		if result := <-results; result.Err != nil || len(result.Changes) != 1 {
			t.Fatalf("result %+v", result)
		}
	}
	got := texts(t, f.user)
	slices.Sort(got)
	if !slices.Equal(got, []string{"Кино", "Книга"}) {
		t.Fatalf("notes %v", got)
	}
}

// What the person does while the model is thinking wins.
func TestDeletingAndSwitchingOffWinOverALearn(t *testing.T) {
	meanwhile := map[string]func(*quipuembed.UserMemory) error{
		"clear": func(user *quipuembed.UserMemory) error { return user.Notes.Clear(bg) },
		"switch off": func(user *quipuembed.UserMemory) error {
			return user.SetEnabled(bg, false, quipuembed.EnabledOptions{})
		},
		// Even with no note to drop.
		"drop": func(user *quipuembed.UserMemory) error {
			_, err := user.Drop(bg, []string{"c1"})
			return err
		},
	}
	for name, act := range meanwhile {
		t.Run(name, func(t *testing.T) {
			held := newHeldModel()
			f := newFixture(t, withModel(held.answering(dislike)))
			results := learning(held, f.user, quipuembed.LearnInput{Message: "Я не люблю ужасы.", From: "c1"})
			check(t, act(f.user))
			close(held.release)
			result := <-results
			want := []quipuembed.Refusal{{Index: 0, Reason: quipuembed.CodeStale}}
			if result.Err != nil || len(result.Changes) != 0 || !reflect.DeepEqual(result.Refused, want) {
				t.Fatalf("result %+v", result)
			}
			if notes := state(t, f.store, "reader").Notes; len(notes) != 0 {
				t.Fatalf("notes %v", notes)
			}
		})
	}
}

func TestARecordRemovedDuringALearnIsNotMadeAgain(t *testing.T) {
	held := newHeldModel()
	f := newFixture(t, withModel(held.answering(dislike)))
	// Makes the record without asking the model.
	check(t, f.user.SetEnabled(bg, true, quipuembed.EnabledOptions{}))
	results := learning(held, f.user, quipuembed.LearnInput{Message: "Я не люблю ужасы."})
	check(t, f.user.Forget(bg))
	close(held.release)
	if result := <-results; !reflect.DeepEqual(result, nothingChanged) {
		t.Fatalf("result %+v", result)
	}
	if savedData(t, f.store, "reader") != "" {
		t.Fatal("made again")
	}
}

func TestThreeRefusedSavesAreAConflictAndTheModelIsAskedOnce(t *testing.T) {
	store := hooked()
	saves := 0
	store.save = func(context.Context, string, string, int64, time.Time) (bool, error) {
		saves++
		return false, nil
	}
	f := newFixture(t, withStore(store), withScript(answer(adds("Reads poetry", "I read poetry"))))
	// Without a record there is nothing to go on with, and the model is not paid for.
	wantCode(t, learn(f.user, "I read poetry").Err, quipuembed.CodeConflict)
	if saves != 3 || len(f.model.Requests()) != 0 {
		t.Fatalf("%d saves, %d requests", saves, len(f.model.Requests()))
	}
	check(t, newFixture(t, withStore(store.Store)).user.SetEnabled(bg, true, quipuembed.EnabledOptions{}))
	saves = 0
	result := learn(f.user, "I read poetry")
	wantCode(t, result.Err, quipuembed.CodeConflict)
	if len(result.Changes) != 0 || result.Changes == nil || saves != 3 || len(f.model.Requests()) != 1 {
		t.Fatalf("result %+v, %d saves", result, saves)
	}
	if counters(t, f.store, "reader")["failed_conflict"] != 2 {
		t.Fatal("not counted")
	}
}

func TestEachFailureHasItsCode(t *testing.T) {
	poetry := withScript(answer(adds("Reads poetry", "A book")))
	failingLoad := hooked()
	failingLoad.load = func(context.Context, string) (*quipuembed.Record, error) { return nil, errDown }
	failingSave := hooked()
	failingSave.save = func(context.Context, string, string, int64, time.Time) (bool, error) {
		return false, errDown
	}
	call := func(reply string, err error) func(*config) {
		return func(c *config) {
			c.call = fits(func(context.Context, []byte) ([]byte, error) { return []byte(reply), err })
		}
	}
	cases := map[string]struct {
		code    quipuembed.Code
		changes []func(*config)
		cause   error
	}{
		"model": {quipuembed.CodeModel,
			[]func(*config){withReplies(embedtest.Reply{Err: errDown})}, errDown},
		"answer":           {quipuembed.CodeAnswer, []func(*config){withScript("not JSON")}, nil},
		"core":             {quipuembed.CodeCore, []func(*config){call("", errDown)}, errDown},
		"unknown code":     {quipuembed.CodeCore, []func(*config){call(`{"ok":false,"error":"new"}`, nil)}, nil},
		"reply not JSON":   {quipuembed.CodeCore, []func(*config){call("garbage", nil)}, nil},
		"reply not object": {quipuembed.CodeCore, []func(*config){call(`[1]`, nil)}, nil},
		"store on load":    {quipuembed.CodeStore, []func(*config){withStore(failingLoad)}, errDown},
		"store on save":    {quipuembed.CodeStore, []func(*config){withStore(failingSave), poetry}, errDown},
	}
	for name, c := range cases {
		t.Run(name, func(t *testing.T) {
			result := learn(newFixture(t, c.changes...).user, "A book")
			wantCode(t, result.Err, c.code)
			if c.cause != nil && quipuembed.CodeOf(result.Err) != "" {
				wantCause(t, result.Err, c.cause)
			}
			result.Err = nil
			if !reflect.DeepEqual(result, nothingChanged) {
				t.Fatalf("result %+v", result)
			}
		})
	}
}

// A reply that should give the record back and gives none must never be saved.
func TestAReplyWithoutStateIsNotSaved(t *testing.T) {
	for _, reply := range []string{
		`{"ok":true}`, `{"ok":true,"state":null}`, `{"ok":true,"state":{}}`, `{"ok":true,"state":[1]}`,
		`{"ok":true,"state":"x"}`,
	} {
		store := hooked()
		saves := countSaves(store)
		f := newFixture(t, withStore(store), func(c *config) {
			c.call = fits(func(context.Context, []byte) ([]byte, error) { return []byte(reply), nil })
		})
		wantCode(t, f.user.SetEnabled(bg, false, quipuembed.EnabledOptions{}), quipuembed.CodeCore)
		_, err := f.user.Notes.Add(bg, "Reads poetry", quipuembed.AddOptions{NoModel: true})
		wantCode(t, err, quipuembed.CodeCore)
		wantCode(t, f.user.Notes.Clear(bg), quipuembed.CodeCore)
		wantCode(t, learn(f.user, "A book").Err, quipuembed.CodeCore)
		if saves() != 0 {
			t.Fatalf("%s was saved", reply)
		}
	}
}

func TestNothingIsWrittenOverABadRecord(t *testing.T) {
	for _, data := range []string{
		"", "not JSON", "null", "{}", " {\n } ", "[]", "3", `{"v":2}`, "{\"v\":1,\"x\":\"\xff\"}",
		`{"v":1} {}`,
	} {
		t.Run(data, func(t *testing.T) {
			f := newFixture(t)
			code := quipuembed.CodeState
			version := must(f.memory.Version(bg))(t)
			if data == `{"v":2}` && version.Contract != 0 {
				code = quipuembed.CodeNewer
			}
			must(f.store.Save(bg, "reader", data, 0, time.Time{}))(t)
			wantCode(t, learn(f.user, "A book").Err, code)
			wantCode(t, f.user.Recall(bg, "A book").Err, code)
			_, err := f.user.Notes.List(bg)
			wantCode(t, err, code)
			_, err = f.user.Notes.Export(bg)
			wantCode(t, err, code)
			_, err = f.user.Enabled(bg)
			wantCode(t, err, code)
			_, err = f.user.Notes.Add(bg, "A new note", quipuembed.AddOptions{})
			wantCode(t, err, code)
			_, err = f.user.Undo(bg, []int64{1})
			wantCode(t, err, code)
			err = f.user.SetEnabled(bg, false, quipuembed.EnabledOptions{Clear: true})
			wantCode(t, err, code)
			if savedData(t, f.store, "reader") != data {
				t.Fatal("written over")
			}
		})
	}
}

// Fields that the wrapper does not know go through the store and the core untouched.
func TestTheRecordIsKeptAsTheCoreWroteIt(t *testing.T) {
	store := hooked()
	var written string
	store.save = func(
		ctx context.Context, user, data string, rev int64, purgeAt time.Time,
	) (bool, error) {
		written = data
		return store.Store.Save(ctx, user, data, rev, purgeAt)
	}
	const given = `{"v":1,"big":9007199254740993,"text":"<a>"}`
	f := newFixture(t, withStore(store), func(c *config) {
		c.call = fits(func(context.Context, []byte) ([]byte, error) {
			return []byte(`{"ok":true,"state":` + given + `,"purgeAt":null}`), nil
		})
	})
	check(t, f.user.SetEnabled(bg, false, quipuembed.EnabledOptions{}))
	if written != given {
		t.Fatalf("written %s", written)
	}
}

func TestADirectRequestIsKnownWithoutModelAndStore(t *testing.T) {
	store := hooked()
	store.load = func(context.Context, string) (*quipuembed.Record, error) {
		t.Error("the store is not needed")
		return nil, errDown
	}
	f := newFixture(t, withStore(store))
	for message, want := range map[string]quipuembed.Asked{
		"Запомни, что я люблю вестерны": quipuembed.AskedRemember,
		"Забудь про вестерны":           quipuembed.AskedForget,
		"Do you remember that film?":    quipuembed.AskedNothing,
		"A film":                        quipuembed.AskedNothing,
	} {
		if got := f.memory.Asks(bg, message); got != want {
			t.Errorf("%q: %q, want %q", message, got, want)
		}
	}
	if len(f.model.Requests()) != 0 {
		t.Fatal("the model was asked")
	}
	broken := newFixture(t, func(c *config) {
		c.call = fits(func(context.Context, []byte) ([]byte, error) { return nil, errDown })
	})
	if got := broken.memory.Asks(bg, "Remember this"); got != quipuembed.AskedNothing {
		t.Fatalf("got %q", got)
	}
}

func TestLearnRecallAndUndo(t *testing.T) {
	f := newFixture(t, withScript(dislike, dislike), func(c *config) { c.Rules = tasteRules })
	const message = "Кстати, я не люблю ужасы."
	learned := f.user.Learn(bg, quipuembed.LearnInput{Message: message, From: "c1"})
	recalled := f.user.Recall(bg, "Что-нибудь страшное?")
	if len(recalled.Used) != 1 || recalled.Used[0].Text != "Не любит фильмы ужасов" {
		t.Fatalf("recalled %+v", recalled)
	}
	undone := must(f.user.Undo(bg, numbers(learned.Changes)))(t)
	if len(undone.Undone) != 1 || undone.Undone[0].By != "model" || len(texts(t, f.user)) != 0 {
		t.Fatalf("undone %+v", undone)
	}
	again := learn(f.user, message)
	if len(again.Refused) != 1 || again.Refused[0].Reason != quipuembed.CodeForgotten {
		t.Fatalf("again %+v", again)
	}
	count := counters(t, f.store, "reader")
	if count["added"] != 1 || count["undone"] != 1 {
		t.Fatalf("counters %v", count)
	}
}
