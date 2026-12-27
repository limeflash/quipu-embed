// What the core is, whether it fits, and records it is too old for.
package quipuembed_test

import (
	"context"
	"os"
	"reflect"
	"strings"
	"sync"
	"testing"
	"time"

	quipuembed "github.com/limeflash/quipu-embed/go"
	"github.com/limeflash/quipu-embed/go/embedtest"
)

var beforeVersions = quipuembed.CoreVersion{Contract: 0, Reads: []int{1}, Writes: 1}

func withCall(call quipuembed.CallFunc) func(*config) {
	return func(c *config) { c.call = call }
}

// untouched checks that all that reads the notes of a person or changes them fails with this code,
// and that the record stays as it was.
func untouched(t *testing.T, f *fixture, code quipuembed.Code) {
	t.Helper()
	before := *must(f.store.Load(bg, "reader"))(t)
	period := ask("2026-05-10", "2026-05-10", "")
	second := func(_ any, err error) error { return err }
	for name, err := range map[string]error{
		"recall":  f.user.Recall(bg, "Кино").Err,
		"learn":   learn(f.user, "Кино").Err,
		"list":    second(f.user.Notes.List(bg)),
		"export":  second(f.user.Notes.Export(bg)),
		"add":     second(f.user.Notes.Add(bg, "Любит кино", quipuembed.AddOptions{})),
		"plain":   second(f.user.Notes.Add(bg, "Любит кино", quipuembed.AddOptions{NoModel: true})),
		"edit":    second(f.user.Notes.Edit(bg, 1, "Любит кино", "")),
		"remove":  second(f.user.Notes.Remove(bg, 1)),
		"clear":   f.user.Notes.Clear(bg),
		"import":  second(f.user.Notes.Import(bg, named("Любит кино"), quipuembed.ImportOptions{})),
		"undo":    second(f.user.Undo(bg, []int64{1})),
		"drop":    second(f.user.Drop(bg, []string{"c1"})),
		"enabled": second(f.user.Enabled(bg)),
		"switch":  f.user.SetEnabled(bg, false, quipuembed.EnabledOptions{}),
		"wipe":    f.user.SetEnabled(bg, false, quipuembed.EnabledOptions{Clear: true}),
		"stats":   second(f.user.Stats(bg, period)),
	} {
		if quipuembed.CodeOf(err) != code {
			t.Errorf("%s: %v, want %q", name, err, code)
		}
	}
	if after := *must(f.store.Load(bg, "reader"))(t); after != before {
		t.Fatalf("written over: %+v", after)
	}
	if len(f.model.Requests()) != 0 {
		t.Fatal("the model was asked")
	}
	if got := counters(t, f.store, "reader")["failed_"+string(code)]; got != 2 {
		t.Fatalf("counted %d", got)
	}
}

// tooNew is the code of the core under test for a record of a higher format: the cores from before
// 0.2.0 call it damaged.
func tooNew(t *testing.T) (code quipuembed.Code, old bool) {
	t.Helper()
	if must(newFixture(t).memory.Version(bg))(t).Contract == 0 {
		return quipuembed.CodeState, true
	}
	return quipuembed.CodeNewer, false
}

func TestTheVersionOfTheCore(t *testing.T) {
	f := newFixture(t)
	got := must(f.memory.Version(bg))(t)
	want := quipuembed.CoreVersion{Version: quipuembed.Version, Contract: 1, Reads: []int{1}, Writes: 1}
	// Only scripts/compat.sh names another core, an earlier one with its own version or none; the
	// one built here must say what it is.
	if os.Getenv("QUIPU_EMBED_WASM") != "" {
		want.Version = got.Version
		if got.Contract == 0 {
			want = beforeVersions
		}
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("version %+v, want %+v", got, want)
	}
	// The app may do what it likes with its copy.
	got.Reads[0] = 9
	if again := must(f.memory.Version(bg))(t); !reflect.DeepEqual(again, want) {
		t.Fatalf("version %+v", again)
	}
}

func TestTheVersionIsAskedAgainAfterAFailure(t *testing.T) {
	asked := 0
	f := newFixture(t, withCall(func(context.Context, []byte) ([]byte, error) {
		asked++
		if asked == 1 {
			return nil, errDown
		}
		return []byte(`{"ok":true,"version":"1.2.3","contract":1,"reads":[1,2],"writes":2}`), nil
	}))
	_, err := f.memory.Version(bg)
	wantCode(t, err, quipuembed.CodeCore)
	wantCause(t, err, errDown)
	for range 2 {
		got := must(f.memory.Version(bg))(t)
		want := quipuembed.CoreVersion{Version: "1.2.3", Contract: 1, Reads: []int{1, 2}, Writes: 2}
		if !reflect.DeepEqual(got, want) || asked != 2 {
			t.Fatalf("version %+v, asked %d times", got, asked)
		}
	}
}

func TestACoreFromBeforeTheCallStillWorks(t *testing.T) {
	f := newFixture(t, withCall(versioned(`{"ok":false,"error":"input"}`, realCall(t))))
	if got := must(f.memory.Version(bg))(t); !reflect.DeepEqual(got, beforeVersions) {
		t.Fatalf("version %+v", got)
	}
	addByHand(t, f.user, "Читает стихи")
	if recalled := f.user.Recall(bg, "Книги"); recalled.Err != nil || recalled.Total != 1 {
		t.Fatalf("recalled %+v", recalled)
	}
}

func TestACoreThatDoesNotFitIsRefusedBeforeAnythingIsDone(t *testing.T) {
	first := newFixture(t)
	addByHand(t, first.user, "Читает стихи")
	record := must(first.store.Load(bg, "reader"))(t)
	store := embedtest.NewStore()
	must(store.Save(bg, "reader", record.Data, 0, start))(t)
	// Another contract may bring any other fields.
	f := newFixture(t, withStore(store),
		withCall(versioned(`{"ok":true,"version":"9.0.0","contract":7,"reads":"all"}`, realCall(t))))
	untouched(t, f, quipuembed.CodeContract)
	_, err := f.memory.Version(bg)
	if want := "the core 9.0.0 has contract 7, this package takes 0 to 1"; err == nil ||
		!strings.Contains(err.Error(), want) {
		t.Fatalf("error %v, want %s", err, want)
	}
	// One error, and not a failure of every record.
	purged, err := f.memory.Purge(bg, 0)
	wantCode(t, err, quipuembed.CodeContract)
	if purged != (quipuembed.PurgeResult{}) {
		t.Fatalf("purged %+v", purged)
	}
}

func TestAReplyThatIsNotAVersionIsAnError(t *testing.T) {
	for _, reply := range []string{
		`null`, `{}`, `{"ok":false,"error":"state"}`, `{"ok":true}`,
		`{"ok":true,"version":"1.0.0","contract":0,"reads":[1],"writes":1}`,
		`{"ok":true,"version":"1.0.0","contract":"1","reads":[1],"writes":1}`,
		`{"ok":true,"version":"","contract":1,"reads":[1],"writes":1}`,
		`{"ok":true,"version":1,"contract":1,"reads":[1],"writes":1}`,
		`{"ok":true,"version":"1.0.0","contract":1,"reads":[],"writes":1}`,
		`{"ok":true,"version":"1.0.0","contract":1,"reads":[null],"writes":1}`,
		`{"ok":true,"version":"1.0.0","contract":1,"reads":[1],"writes":null}`,
	} {
		_, err := newFixture(t, withCall(versioned(reply, nil))).memory.Version(bg)
		if quipuembed.CodeOf(err) != quipuembed.CodeCore {
			t.Errorf("%s: %v", reply, err)
		}
	}
}

func TestNothingIsWrittenOverANewerRecord(t *testing.T) {
	made := newFixture(t)
	addByHand(t, made.user, "Читает стихи")
	must(made.user.Notes.Edit(bg, 1, "Читает книги", ""))(t)
	good := savedData(t, made.store, "reader")
	code, old := tooNew(t)
	places := map[string]string{"format": `{"v":1`}
	if !old {
		// The cores before 0.2.0 drop an unknown field: the reason why format 1 gets no new one.
		places["record"] = `{"v":1`
		places["note"] = `"notes":[{"id":1`
		places["log"] = `"log":[{"n":1`
		places["note in the log"] = `"prev":{"id":1`
	}
	for name, place := range places {
		t.Run(name, func(t *testing.T) {
			with := place + `,"mood":"бодрое"`
			if name == "format" {
				with = `{"v":2`
			}
			data := strings.Replace(good, place, with, 1)
			if data == good {
				t.Fatalf("no %s in %s", place, good)
			}
			store := embedtest.NewStore()
			must(store.Save(bg, "reader", data, 0, start))(t)
			f := newFixture(t, withStore(store))
			untouched(t, f, code)
			if purged := must(f.memory.Purge(bg, 0))(t); purged != (quipuembed.PurgeResult{Failed: 1}) {
				t.Fatalf("purged %+v", purged)
			}
			if savedData(t, store, "reader") != data {
				t.Fatal("written over")
			}
		})
	}
}

func TestARecordThatBecomesNewerOnTheWayIsLeftAsItIs(t *testing.T) {
	const data = `{"v":2,"mood":"бодрое"}`
	code, _ := tooNew(t)
	takeOver := func(store quipuembed.Store) {
		var rev int64
		if record := must(store.Load(bg, "reader"))(t); record != nil {
			rev = record.Rev
		}
		must(store.Save(bg, "reader", data, rev, time.Time{}))(t)
	}

	t.Run("while the model is thinking", func(t *testing.T) {
		store := embedtest.NewStore()
		f := newFixture(t, withStore(store), withModel(
			func(context.Context, quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
				takeOver(store)
				return quipuembed.ModelReply{Text: answer(adds("Любит кино", "люблю кино"))}, nil
			}))
		wantCode(t, learn(f.user, "Я люблю кино").Err, code)
		if savedData(t, store, "reader") != data {
			t.Fatal("written over")
		}
	})
	t.Run("between the read and the save", func(t *testing.T) {
		store := hooked()
		saves := 0
		store.save = func(
			ctx context.Context, user, given string, rev int64, purgeAt time.Time,
		) (bool, error) {
			saves++
			takeOver(store.Store)
			return store.Store.Save(ctx, user, given, rev, purgeAt)
		}
		f := newFixture(t, withStore(store))
		wantCode(t, f.user.SetEnabled(bg, false, quipuembed.EnabledOptions{}), code)
		if saves != 1 || savedData(t, store, "reader") != data {
			t.Fatalf("written over, %d saves", saves)
		}
	})
}

func TestTheFirstCallsAtOnce(t *testing.T) {
	for name, c := range map[string]struct {
		code    quipuembed.Code
		changes []func(*config)
	}{
		"a core that fits": {"", nil},
		"a core that does not": {quipuembed.CodeContract, []func(*config){
			withCall(versioned(`{"ok":true,"contract":2}`, nil)),
		}},
	} {
		t.Run(name, func(t *testing.T) {
			f := newFixture(t, c.changes...)
			begin := make(chan struct{})
			var waiting sync.WaitGroup
			for i := range 32 {
				waiting.Go(func() {
					<-begin
					err := f.user.Recall(bg, "Кино").Err
					if i%2 == 0 {
						_, err = f.memory.Version(bg)
					}
					if quipuembed.CodeOf(err) != c.code {
						t.Errorf("error %v, want %q", err, c.code)
					}
				})
			}
			close(begin)
			waiting.Wait()
		})
	}
}
