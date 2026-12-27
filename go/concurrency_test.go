package quipuembed_test

import (
	"context"
	"fmt"
	"slices"
	"strings"
	"sync"
	"testing"

	quipuembed "github.com/limeflash/quipu-embed/go"
	"github.com/limeflash/quipu-embed/go/embedtest"
)

// about adds a note that names the person who is being learned about.
func about(_ context.Context, request quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
	return quipuembed.ModelReply{
		Text:     answer(adds("Любит книги ("+request.UserID+")", "Я люблю книги")),
		TokensIn: 1,
	}, nil
}

func TestFortyPeopleAtOnceSeeOnlyTheirOwn(t *testing.T) {
	f := newFixture(t, withModel(about))
	var waiting sync.WaitGroup
	for i := range 40 {
		id := fmt.Sprintf("person-%02d", i)
		user := f.person(t, id)
		waiting.Go(func() {
			own := "Любит книги (" + id + ")"
			for range 3 {
				if result := learn(user, "Я люблю книги"); result.Err != nil {
					t.Error(result.Err)
				}
				recalled := user.Recall(bg, "Что почитать?")
				if recalled.Err != nil || len(recalled.Used) != 1 || recalled.Used[0].Text != own {
					t.Errorf("%s recalls %+v", id, recalled)
				}
			}
		})
	}
	waiting.Wait()
	stats := must(f.memory.Admin.Stats(bg, ask("2026-05-10", "2026-05-10", "")))(t)
	got := stats.Totals
	if got.People != 40 || got.Answers != 120 || got.Learns != 120 || got.Added != 40 || got.TokensIn != 120 {
		t.Fatalf("totals %+v", got)
	}
}

func TestTwoStoresKeepTheSameIDApart(t *testing.T) {
	first := newFixture(t, withScript(answer(adds("Reads poetry", "I read poetry"))))
	second := newFixture(t)
	learn(first.user, "I read poetry")
	addByHand(t, second.user, "Watches films")
	var waiting sync.WaitGroup
	for f, want := range map[*fixture]string{first: "Reads poetry", second: "Watches films"} {
		waiting.Go(func() {
			for range 10 {
				recalled := f.user.Recall(bg, "x")
				if len(recalled.Used) != 1 || recalled.Used[0].Text != want {
					t.Errorf("recalls %+v, want %q", recalled, want)
				}
			}
		})
	}
	waiting.Wait()
}

// Writers race on one person, by hand and from conversations: whatever was reported as saved is
// there at the end.
func TestWritersOnOnePersonLoseNothing(t *testing.T) {
	f := newFixture(t, withModel(
		func(_ context.Context, request quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
			_, message, _ := strings.Cut(request.User, "<message>\n")
			word, _, _ := strings.Cut(message, "\n")
			return quipuembed.ModelReply{Text: answer(adds(word, word))}, nil
		}))
	var (
		mu       sync.Mutex
		reported []string
		waiting  sync.WaitGroup
	)
	report := func(text string) {
		mu.Lock()
		defer mu.Unlock()
		reported = append(reported, text)
	}
	for writer := range 6 {
		waiting.Go(func() {
			for i := range 5 {
				text := fmt.Sprintf("Заметка %d от %d", i, writer)
				for {
					var err error
					if writer%2 == 0 {
						_, err = f.user.Notes.Add(bg, text, quipuembed.AddOptions{NoModel: true})
					} else {
						err = learn(f.user, text).Err
					}
					if err == nil {
						report(text)
						break
					}
					if quipuembed.CodeOf(err) != quipuembed.CodeConflict {
						t.Error(err)
						return
					}
				}
			}
		})
	}
	waiting.Wait()
	got := texts(t, f.user)
	slices.Sort(got)
	slices.Sort(reported)
	if !slices.Equal(got, reported) || len(got) != 30 {
		t.Fatalf("saved %v, reported %v", got, reported)
	}
}

func TestCloseWhileCallsRun(t *testing.T) {
	memory := must(quipuembed.New(quipuembed.Options{
		Wasm: quipuembed.WasmBytes(t), Store: embedtest.NewStore(), Model: embedtest.NewModel().Ask,
	}))(t)
	started := make(chan struct{}, 32)
	var waiting sync.WaitGroup
	for range 16 {
		waiting.Go(func() {
			first := true
			for {
				// Every answer until Close is a right one; after it there is none.
				asked := memory.Asks(bg, "Запомни: я читаю")
				if first {
					started <- struct{}{}
					first = false
				}
				if asked == quipuembed.AskedNothing {
					return
				}
				if asked != quipuembed.AskedRemember {
					t.Errorf("asked %q", asked)
				}
			}
		})
	}
	<-started
	waiting.Go(func() { check(t, memory.Close()) })
	waiting.Go(func() { check(t, memory.Close()) })
	waiting.Wait()
}

func TestEmbedtestIsSafeForConcurrentUse(t *testing.T) {
	store, model := embedtest.NewStore(), embedtest.NewModel(embedtest.Reply{Text: "one"})
	var waiting sync.WaitGroup
	for range 8 {
		waiting.Go(func() {
			_, _ = model.Ask(bg, quipuembed.ModelRequest{})
			model.Requests()
			_, _ = store.Save(bg, "a", "{}", 0, start)
			_, _ = store.Load(bg, "a")
			_, _ = store.Due(bg, start, 5)
			_ = store.Count(bg, "a", "2026-01-01", map[string]int64{"answers": 1})
			_, _ = store.Counts(bg, quipuembed.CountsQuery{From: "2026-01-01", To: "2026-01-01"})
		})
	}
	waiting.Wait()
	if len(model.Requests()) != 8 || counters(t, store, "a")["answers"] != 8 {
		t.Fatal("lost calls")
	}
}
