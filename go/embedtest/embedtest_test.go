package embedtest_test

import (
	"context"
	"errors"
	"slices"
	"strings"
	"testing"
	"time"

	quipuembed "github.com/limeflash/quipu-embed/go"
	"github.com/limeflash/quipu-embed/go/embedtest"
)

var bg = context.Background()

func TestTheStoreKeepsRevisionsAndSaysWhatIsDue(t *testing.T) {
	store := embedtest.NewStore()
	now := time.Date(2026, 5, 10, 12, 0, 0, 0, time.UTC)
	save := func(user string, rev int64, purgeAt time.Time) bool {
		t.Helper()
		saved, err := store.Save(bg, user, "{}", rev, purgeAt)
		if err != nil {
			t.Fatal(err)
		}
		return saved
	}
	due := func(limit int) []string {
		t.Helper()
		users, err := store.Due(bg, now.Add(2*time.Hour), limit)
		if err != nil {
			t.Fatal(err)
		}
		return users
	}
	if !save("a", 0, now.Add(2*time.Hour)) || save("a", 0, time.Time{}) {
		t.Fatal("a new record is saved once")
	}
	save("b", 0, now.Add(time.Hour))
	save("c", 0, time.Time{})
	save("later", 0, now.Add(3*time.Hour))
	if !slices.Equal(due(5), []string{"b", "a"}) || !slices.Equal(due(1), []string{"b"}) {
		t.Fatalf("due %v", due(5))
	}
	old, err := store.Load(bg, "a")
	if err != nil || old == nil || old.Rev == 0 || old.Data != "{}" {
		t.Fatalf("record %+v, %v", old, err)
	}
	if err := store.Forget(bg, "a"); err != nil {
		t.Fatal(err)
	}
	if record, _ := store.Load(bg, "a"); record != nil {
		t.Fatal("still there")
	}
	// A record made again is not taken for the old one.
	if !save("a", 0, time.Time{}) || save("a", old.Rev, time.Time{}) {
		t.Fatal("a revision was used again")
	}
}

func TestTheStoreAddsAndCopiesCounters(t *testing.T) {
	store := embedtest.NewStore()
	for _, on := range []string{"2026-01-02", "2026-01-01", "2026-01-01", "2026-02-01"} {
		if err := store.Count(bg, "a", on, map[string]int64{"answers": 1}); err != nil {
			t.Fatal(err)
		}
	}
	_ = store.Count(bg, "b", "2026-01-01", map[string]int64{"answers": 5})
	query := quipuembed.CountsQuery{From: "2026-01-01", To: "2026-01-31"}
	rows, err := store.Counts(bg, query)
	if err != nil || len(rows) != 3 || rows[0].User != "a" || rows[0].Counters["answers"] != 2 ||
		rows[1].User != "b" || rows[2].Day != "2026-01-02" {
		t.Fatalf("rows %+v, %v", rows, err)
	}
	rows[0].Counters["answers"] = 100
	query.User = "a"
	again, _ := store.Counts(bg, query)
	if len(again) != 2 || again[0].Counters["answers"] != 2 {
		t.Fatalf("rows %+v", again)
	}
}

func TestTheModelAnswersInOrderFailsAndRecords(t *testing.T) {
	down := errors.New("down")
	model := embedtest.NewModel(embedtest.Reply{Text: "один"}, embedtest.Reply{Err: down},
		embedtest.Reply{Text: "two", TokensIn: 3, TokensOut: 1})
	var ask quipuembed.Model = model.Ask
	first, err := ask(bg, quipuembed.ModelRequest{UserID: "a"})
	if err != nil || first.Text != "один" {
		t.Fatalf("first %+v, %v", first, err)
	}
	if _, err := ask(bg, quipuembed.ModelRequest{}); !errors.Is(err, down) {
		t.Fatal(err)
	}
	if third, _ := ask(bg, quipuembed.ModelRequest{}); third.TokensIn != 3 || third.TokensOut != 1 {
		t.Fatalf("third %+v", third)
	}
	if last, _ := ask(bg, quipuembed.ModelRequest{}); !strings.Contains(last.Text, `"changes":[]`) {
		t.Fatalf("last %+v", last)
	}
	requests := model.Requests()
	requests[0].UserID = "changed"
	if len(requests) != 4 || model.Requests()[0].UserID != "a" {
		t.Fatalf("requests %+v", requests)
	}
}
