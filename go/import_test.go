// Notes the app already has, moved in with Notes.Import.
package quipuembed_test

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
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

// lacksImport tells whether the core under test is an earlier one, named by scripts/compat.sh,
// that does not know the call. The one built here must know it.
func lacksImport(t *testing.T) bool {
	t.Helper()
	if os.Getenv("QUIPU_EMBED_WASM") == "" {
		return false
	}
	reply := must(realCall(t)(bg, []byte(`{"do":"import","notes":[]}`)))(t)
	var head struct {
		OK bool `json:"ok"`
	}
	check(t, json.Unmarshal(reply, &head))
	return !head.OK
}

// importing is a fixture for a test that needs the core to know the call.
func importing(t *testing.T, changes ...func(*config)) *fixture {
	t.Helper()
	if lacksImport(t) {
		t.Skip("the core under test has no import")
	}
	return newFixture(t, changes...)
}

func named(texts ...string) []quipuembed.ImportNote {
	notes := make([]quipuembed.ImportNote, len(texts))
	for i, text := range texts {
		notes[i] = quipuembed.ImportNote{Text: text}
	}
	return notes
}

func importNotes(
	t testing.TB, user *quipuembed.UserMemory, notes []quipuembed.ImportNote,
) []quipuembed.ImportResult {
	t.Helper()
	return must(user.Notes.Import(bg, notes, quipuembed.ImportOptions{}))(t)
}

func wantResults(t testing.TB, got []quipuembed.ImportResult, want ...quipuembed.ImportResult) {
	t.Helper()
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("results %+v, want %+v", got, want)
	}
}

func took(id int64) quipuembed.ImportResult { return quipuembed.ImportResult{ID: id} }

func knownAs(id int64) quipuembed.ImportResult {
	return quipuembed.ImportResult{ID: id, Reason: quipuembed.CodeKnown}
}

func refused(reason quipuembed.Code) quipuembed.ImportResult {
	return quipuembed.ImportResult{Reason: reason}
}

func TestImportTakesOrRefusesEachNoteInOneLoadAndOneSave(t *testing.T) {
	store := hooked()
	saves := countSaves(store)
	loads, counted := 0, 0
	store.load = func(ctx context.Context, user string) (*quipuembed.Record, error) {
		loads++
		return store.Store.Load(ctx, user)
	}
	store.count = func(context.Context, string, string, map[string]int64) error {
		counted++
		return nil
	}
	f := importing(t, withStore(store),
		func(c *config) { c.Rules.Groups = []quipuembed.Group{{ID: "taste"}} },
		func(c *config) { c.Rules.Fallback = "taste" })
	check(t, newFixture(t, withStore(store.Store)).user.SetEnabled(bg, true, quipuembed.EnabledOptions{}))
	list := []quipuembed.ImportNote{
		{Text: "Не любит фильмы ужасов", Group: "taste", Person: "u7", Created: time.UnixMilli(1000)},
		{Text: "пароль qwerty123"},
		{Text: "Держит сервер в кладовке", Group: "nowhere", Person: "u9"},
		{Text: "не любит фильмы УЖАСОВ!"},
		{Text: ""},
	}
	options := quipuembed.ImportOptions{People: []quipuembed.Person{{ID: "u7", Name: "Ann"}}}
	wantResults(t, must(f.user.Notes.Import(bg, list, options))(t), took(1),
		refused(quipuembed.CodeSecret), took(2), knownAs(1), refused(quipuembed.CodeText))
	if loads != 1 || saves() != 1 || counted != 0 || len(f.model.Requests()) != 0 {
		t.Fatalf("%d loads, %d saves, %d counts", loads, saves(), counted)
	}
	now := start.UnixMilli()
	want := []quipuembed.Note{
		{ID: 1, Text: "Не любит фильмы ужасов", Group: "taste", Person: "u7", Source: "user",
			Created: 1000, Changed: 1000},
		{ID: 2, Text: "Держит сервер в кладовке", Group: "taste", Source: "user",
			Created: now, Changed: now},
	}
	got := state(t, f.store, "reader")
	for i := range got.Notes {
		got.Notes[i].Message = ""
	}
	if !reflect.DeepEqual(got.Notes, want) || len(got.Log) != 0 {
		t.Fatalf("notes %+v, log %d", got.Notes, len(got.Log))
	}
}

func TestImportDates(t *testing.T) {
	f := importing(t)
	list := []quipuembed.ImportNote{
		{Text: "без даты"},
		{Text: "начало счёта", Created: time.UnixMilli(0)},
		{Text: "давно", Created: time.UnixMilli(5)},
		{Text: "потом", Created: start.Add(day)},
		{Text: "до 1970", Created: time.Date(1969, 12, 31, 0, 0, 0, 0, time.UTC)},
	}
	wantResults(t, importNotes(t, f.user, list),
		took(1), took(2), took(3), took(4), refused(quipuembed.CodeDate))
	var created []int64
	for _, note := range must(f.user.Notes.List(bg))(t) {
		created = append(created, note.Created)
	}
	now := start.UnixMilli()
	if want := []int64{now, now, 5, now}; !slices.Equal(created, want) {
		t.Fatalf("created %v, want %v", created, want)
	}
}

func TestImportThatTakesNothingSavesNothing(t *testing.T) {
	store := hooked()
	saves := countSaves(store)
	loads := 0
	store.load = func(ctx context.Context, user string) (*quipuembed.Record, error) {
		loads++
		return store.Store.Load(ctx, user)
	}
	f := importing(t, withStore(store))
	for _, none := range [][]quipuembed.ImportNote{nil, {}} {
		got := importNotes(t, f.user, none)
		if got == nil || len(got) != 0 || loads != 0 {
			t.Fatalf("results %#v, %d loads", got, loads)
		}
	}
	wantResults(t, importNotes(t, f.user, named("", "password 1234")),
		refused(quipuembed.CodeText), refused(quipuembed.CodeSecret))
	// A record is begun before the core is asked, and no more than that.
	importNotes(t, f.user, named("", "password 1234"))
	if loads != 3 || saves() != 1 {
		t.Fatalf("%d loads, %d saves", loads, saves())
	}
	wantNoNotes(t, f.store, "reader")
}

func TestImportOfTooManyTakesNothing(t *testing.T) {
	f := importing(t)
	var texts []string
	for i := range 201 {
		texts = append(texts, fmt.Sprintf("Заметка %d", i))
	}
	_, err := f.user.Notes.Import(bg, named(texts...), quipuembed.ImportOptions{})
	wantCode(t, err, quipuembed.CodeInput)
	wantNoNotes(t, f.store, "reader")
	if got := importNotes(t, f.user, named(texts[:200]...)); len(got) != 200 {
		t.Fatalf("%d results", len(got))
	}
}

func TestImportWorksWithMemorySwitchedOff(t *testing.T) {
	f := importing(t)
	check(t, f.user.SetEnabled(bg, false, quipuembed.EnabledOptions{}))
	wantResults(t, importNotes(t, f.user, named("Читает стихи")), took(1))
	if must(f.user.Enabled(bg))(t) {
		t.Fatal("switched on")
	}
}

func TestImportRepeatedAfterALostAnswerMakesNoCopy(t *testing.T) {
	store := hooked()
	lost := false
	store.save = func(
		ctx context.Context, user, data string, rev int64, purgeAt time.Time,
	) (bool, error) {
		saved, err := store.Store.Save(ctx, user, data, rev, purgeAt)
		if lost {
			lost = false
			return false, errDown
		}
		return saved, err
	}
	f := importing(t, withStore(store))
	list := named("Читает стихи", "Держит кота")
	check(t, f.user.SetEnabled(bg, true, quipuembed.EnabledOptions{}))
	lost = true
	_, err := f.user.Notes.Import(bg, list, quipuembed.ImportOptions{})
	wantCode(t, err, quipuembed.CodeStore)
	wantResults(t, importNotes(t, f.user, list), knownAs(1), knownAs(2))
	if got := texts(t, f.user); len(got) != 2 {
		t.Fatalf("notes %v", got)
	}
}

func TestImportRepeatedAfterAnEditAndARemoval(t *testing.T) {
	f := importing(t)
	list := named("Читает стихи", "Держит кота")
	importNotes(t, f.user, list)
	must(f.user.Notes.Edit(bg, 1, "Читает книги", ""))(t)
	removed := must(f.user.Notes.Remove(bg, 2))(t)
	wantResults(t, importNotes(t, f.user, list), knownAs(1), refused(quipuembed.CodeForgotten))
	must(f.user.Undo(bg, numbers(removed)))(t)
	wantResults(t, importNotes(t, f.user, list), knownAs(1), knownAs(2))
}

func TestImportTriesAgainAfterAConflict(t *testing.T) {
	store := hooked()
	other := newFixture(t, withStore(store.Store))
	saves := 0
	store.save = func(
		ctx context.Context, user, data string, rev int64, purgeAt time.Time,
	) (bool, error) {
		saves++
		if saves == 1 {
			addByHand(t, other.user, "Ходит в горы")
		}
		return store.Store.Save(ctx, user, data, rev, purgeAt)
	}
	f := importing(t, withStore(store))
	wantResults(t, importNotes(t, f.user, named("Читает стихи")), took(2))
	if got := texts(t, f.user); saves != 2 ||
		!slices.Equal(got, []string{"Ходит в горы", "Читает стихи"}) {
		t.Fatalf("notes %v, %d saves", got, saves)
	}
}

func TestImportBesideALearnThatWaitsForTheModelLosesNeither(t *testing.T) {
	asked, release := make(chan struct{}), make(chan struct{})
	f := importing(t, withModel(
		func(context.Context, quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
			close(asked)
			<-release
			return quipuembed.ModelReply{Text: answer(adds("Любит кино", "люблю кино"))}, nil
		}))
	learned := make(chan quipuembed.LearnResult)
	go func() { learned <- learn(f.user, "Я люблю кино") }()
	<-asked
	wantResults(t, importNotes(t, f.user, named("Читает стихи")), took(1))
	close(release)
	if got := <-learned; got.Err != nil || len(got.Changes) != 1 {
		t.Fatalf("learned %+v", got)
	}
	if got := texts(t, f.user); !slices.Equal(got, []string{"Читает стихи", "Любит кино"}) {
		t.Fatalf("notes %v", got)
	}
}

func TestImportsAtOnceMakeNoSecondCopy(t *testing.T) {
	f := importing(t)
	list := named("Читает стихи", "Держит кота", "Ходит в горы")
	for round := range 20 {
		user := f.person(t, fmt.Sprintf("reader %d", round))
		var got [2][]quipuembed.ImportResult
		var failed [2]error
		var waiting sync.WaitGroup
		for i := range got {
			waiting.Go(func() {
				got[i], failed[i] = user.Notes.Import(bg, list, quipuembed.ImportOptions{})
			})
		}
		waiting.Wait()
		check(t, failed[0])
		check(t, failed[1])
		// One of them was first.
		if got[0][0].Reason != "" {
			got[0], got[1] = got[1], got[0]
		}
		wantResults(t, got[0], took(1), took(2), took(3))
		wantResults(t, got[1], knownAs(1), knownAs(2), knownAs(3))
		if kept := texts(t, user); len(kept) != 3 {
			t.Fatalf("notes %v", kept)
		}
	}
}

func TestImportWritesNothingOverANewerRecord(t *testing.T) {
	const data = `{"v":2,"mood":"бодрое"}`
	store := embedtest.NewStore()
	must(store.Save(bg, "reader", data, 0, time.Time{}))(t)
	f := importing(t, withStore(store))
	code, _ := tooNew(t)
	_, err := f.user.Notes.Import(bg, named("Читает стихи"), quipuembed.ImportOptions{})
	wantCode(t, err, code)
	if savedData(t, store, "reader") != data {
		t.Fatal("written over")
	}
}

// beforeImport is the core under test as one from before the call: itself when it is that old.
func beforeImport(t *testing.T) quipuembed.CallFunc {
	t.Helper()
	call := realCall(t)
	if lacksImport(t) {
		return call
	}
	return func(ctx context.Context, request []byte) ([]byte, error) {
		if bytes.Contains(request, []byte(`"do":"import"`)) {
			return []byte(`{"ok":false,"error":"input"}`), nil
		}
		return call(ctx, request)
	}
}

func TestImportWithACoreTooOldForItSaysSoAndChangesNothing(t *testing.T) {
	store := hooked()
	saves := countSaves(store)
	f := newFixture(t, withStore(store), withCall(beforeImport(t)))
	unsupported := func() {
		t.Helper()
		got, err := f.user.Notes.Import(bg, named("Читает стихи"), quipuembed.ImportOptions{})
		wantCode(t, err, quipuembed.CodeUnsupported)
		if got != nil || !strings.Contains(err.Error(), "no note was changed") {
			t.Fatalf("results %v, error %v", got, err)
		}
	}
	unsupported()
	wantNoNotes(t, f.store, "reader")
	addByHand(t, f.user, "Держит кота")
	before := savedData(t, f.store, "reader")
	unsupported()
	if savedData(t, f.store, "reader") != before || saves() != 2 {
		t.Fatalf("written over, %d saves", saves())
	}
}
