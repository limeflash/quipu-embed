// What the tests of the wrapper share: the real core, a store in memory and a scripted model.
package quipuembed_test

import (
	"context"
	"encoding/json"
	"errors"
	"sync"
	"testing"
	"time"

	quipuembed "github.com/limeflash/quipu-embed/go"
	"github.com/limeflash/quipu-embed/go/embedtest"
)

var start = time.Date(2026, 5, 10, 12, 0, 0, 0, time.UTC)

const day = 24 * time.Hour

var errDown = errors.New("down")

type clock struct {
	mu   sync.Mutex
	time time.Time
}

func (c *clock) Now() time.Time {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.time
}

func (c *clock) Set(to time.Time) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.time = to
}

func (c *clock) Advance(by time.Duration) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.time = c.time.Add(by)
}

var sharedCore struct {
	once sync.Once
	core quipuembed.Wasm
}

// realCall calls the real core, compiled once for all tests.
func realCall(tb testing.TB) quipuembed.CallFunc {
	tb.Helper()
	wasm := quipuembed.WasmBytes(tb)
	sharedCore.once.Do(func() { sharedCore.core = quipuembed.NewWasm(wasm) })
	return sharedCore.core.Call
}

// fits makes a stand-in for the core one that fits: the version is answered, the rest is call's.
func fits(call quipuembed.CallFunc) quipuembed.CallFunc {
	return versioned(`{"ok":true,"version":"0.0.0","contract":1,"reads":[1],"writes":1}`, call)
}

// versioned is a core that gives this reply to the call for its version.
func versioned(reply string, call quipuembed.CallFunc) quipuembed.CallFunc {
	return func(ctx context.Context, request []byte) ([]byte, error) {
		if string(request) == `{"do":"version"}` {
			return []byte(reply), nil
		}
		return call(ctx, request)
	}
}

// config is what a test may change before the Memory is made.
type config struct {
	quipuembed.Options
	script []embedtest.Reply
	call   quipuembed.CallFunc // nil: the real core
}

type fixture struct {
	memory *quipuembed.Memory
	user   *quipuembed.UserMemory
	store  quipuembed.Store
	model  *embedtest.Model
	clock  *clock
}

func newFixture(t testing.TB, changes ...func(*config)) *fixture {
	t.Helper()
	made := &fixture{clock: &clock{time: start}}
	c := config{Options: quipuembed.Options{
		Store: embedtest.NewStore(),
		Now:   made.clock.Now,
		// Generous: the race detector and a busy machine are slow.
		Limits: quipuembed.Limits{Learn: 20 * time.Second, Recall: 10 * time.Second},
	}}
	for _, change := range changes {
		change(&c)
	}
	made.model = embedtest.NewModel(c.script...)
	if c.Model == nil {
		c.Model = made.model.Ask
	}
	if c.call == nil {
		c.call = realCall(t)
	}
	made.store = c.Store
	memory, err := quipuembed.NewWithCall(c.Options, c.call)
	if err != nil {
		t.Fatal(err)
	}
	made.memory = memory
	made.user = made.person(t, "reader")
	return made
}

func (f *fixture) person(t testing.TB, id string) *quipuembed.UserMemory {
	t.Helper()
	user, err := f.memory.ForUser(id)
	if err != nil {
		t.Fatal(err)
	}
	return user
}

func withStore(store quipuembed.Store) func(*config) {
	return func(c *config) { c.Store = store }
}

func withModel(model quipuembed.Model) func(*config) {
	return func(c *config) { c.Model = model }
}

func withScript(replies ...string) func(*config) {
	return func(c *config) {
		for _, text := range replies {
			c.script = append(c.script, embedtest.Reply{Text: text})
		}
	}
}

func withReplies(replies ...embedtest.Reply) func(*config) {
	return func(c *config) { c.script = replies }
}

func withLimits(limits quipuembed.Limits) func(*config) {
	return func(c *config) { c.Limits = limits }
}

// hooks is a store whose calls a test may replace.
type hooks struct {
	quipuembed.Store
	load   func(ctx context.Context, user string) (*quipuembed.Record, error)
	save   func(ctx context.Context, user, data string, rev int64, purgeAt time.Time) (bool, error)
	due    func(ctx context.Context, now time.Time, limit int) ([]string, error)
	count  func(ctx context.Context, user, day string, counters map[string]int64) error
	counts func(ctx context.Context, query quipuembed.CountsQuery) ([]quipuembed.CounterRow, error)
	forget func(ctx context.Context, user string) error
}

func hooked() *hooks { return &hooks{Store: embedtest.NewStore()} }

func (h *hooks) Load(ctx context.Context, user string) (*quipuembed.Record, error) {
	if h.load != nil {
		return h.load(ctx, user)
	}
	return h.Store.Load(ctx, user)
}

func (h *hooks) Save(
	ctx context.Context, user, data string, rev int64, purgeAt time.Time,
) (bool, error) {
	if h.save != nil {
		return h.save(ctx, user, data, rev, purgeAt)
	}
	return h.Store.Save(ctx, user, data, rev, purgeAt)
}

func (h *hooks) Due(ctx context.Context, now time.Time, limit int) ([]string, error) {
	if h.due != nil {
		return h.due(ctx, now, limit)
	}
	return h.Store.Due(ctx, now, limit)
}

func (h *hooks) Count(
	ctx context.Context, user, on string, counters map[string]int64,
) error {
	if h.count != nil {
		return h.count(ctx, user, on, counters)
	}
	return h.Store.Count(ctx, user, on, counters)
}

func (h *hooks) Counts(
	ctx context.Context, query quipuembed.CountsQuery,
) ([]quipuembed.CounterRow, error) {
	if h.counts != nil {
		return h.counts(ctx, query)
	}
	return h.Store.Counts(ctx, query)
}

func (h *hooks) Forget(ctx context.Context, user string) error {
	if h.forget != nil {
		return h.forget(ctx, user)
	}
	return h.Store.Forget(ctx, user)
}

// countSaves says how many saves the store was given.
func countSaves(store *hooks) func() int {
	var mu sync.Mutex
	saves := 0
	inner := store.Store
	store.save = func(
		ctx context.Context, user, data string, rev int64, purgeAt time.Time,
	) (bool, error) {
		mu.Lock()
		saves++
		mu.Unlock()
		return inner.Save(ctx, user, data, rev, purgeAt)
	}
	return func() int {
		mu.Lock()
		defer mu.Unlock()
		return saves
	}
}

// change is one change the model proposes.
type change map[string]any

func adds(text, quote string) change {
	return change{"do": "add", "text": text, "quote": quote}
}

// answer is a reply of the model that proposes these changes.
func answer(changes ...change) string {
	if changes == nil {
		changes = []change{}
	}
	data, err := json.Marshal(map[string]any{"said": []string{}, "changes": changes})
	if err != nil {
		panic(err)
	}
	return string(data)
}

func must[T any](value T, err error) func(testing.TB) T {
	return func(t testing.TB) T {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
		return value
	}
}

func check(t testing.TB, err error) {
	t.Helper()
	if err != nil {
		t.Fatal(err)
	}
}

func wantCode(t testing.TB, err error, code quipuembed.Code) {
	t.Helper()
	var ours *quipuembed.Error
	if quipuembed.CodeOf(err) != code || !errors.As(err, &ours) {
		t.Fatalf("error %v, want code %q", err, code)
	}
}

// savedData is the stored record, empty when there is none.
func savedData(t testing.TB, store quipuembed.Store, user string) string {
	t.Helper()
	record := must(store.Load(context.Background(), user))(t)
	if record == nil {
		return ""
	}
	return record.Data
}

type saved struct {
	On    bool              `json:"on"`
	Epoch int64             `json:"epoch"`
	Notes []quipuembed.Note `json:"notes"`
	Log   []json.RawMessage `json:"log"`
}

func state(t testing.TB, store quipuembed.Store, user string) saved {
	t.Helper()
	var read saved
	check(t, json.Unmarshal([]byte(savedData(t, store, user)), &read))
	return read
}

// wantNoNotes accepts a record with nothing in it: a call that may write begins one.
func wantNoNotes(t testing.TB, store quipuembed.Store, user string) {
	t.Helper()
	if savedData(t, store, user) != "" && len(state(t, store, user).Notes) != 0 {
		t.Fatalf("saved %s", savedData(t, store, user))
	}
}

// counters adds up the days of a person.
func counters(t testing.TB, store quipuembed.Store, user string) map[string]int64 {
	t.Helper()
	rows := must(store.Counts(context.Background(), quipuembed.CountsQuery{
		User: user, From: "0000-01-01", To: "9999-12-31",
	}))(t)
	totals := map[string]int64{}
	for _, row := range rows {
		for name, value := range row.Counters {
			totals[name] += value
		}
	}
	return totals
}

func texts(t testing.TB, user *quipuembed.UserMemory) []string {
	t.Helper()
	notes := must(user.Notes.List(context.Background()))(t)
	list := make([]string, len(notes))
	for i, note := range notes {
		list[i] = note.Text
	}
	return list
}

func numbers(changes []quipuembed.Change) []int64 {
	list := make([]int64, len(changes))
	for i, made := range changes {
		list[i] = made.N
	}
	return list
}

func learn(user *quipuembed.UserMemory, message string) quipuembed.LearnResult {
	return user.Learn(context.Background(), quipuembed.LearnInput{Message: message})
}

func addByHand(t testing.TB, user *quipuembed.UserMemory, text string) []quipuembed.Change {
	t.Helper()
	return must(user.Notes.Add(context.Background(), text, quipuembed.AddOptions{NoModel: true}))(t)
}

func wantCause(t testing.TB, err, cause error) {
	t.Helper()
	if !errors.Is(err, cause) {
		t.Fatalf("%v does not wrap %v", err, cause)
	}
}
