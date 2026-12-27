package quipuembed_test

import (
	"context"
	"encoding/json"
	"reflect"
	"slices"
	"strings"
	"testing"
	"time"
	_ "time/tzdata" // the test of the clock change needs a zone on any machine

	quipuembed "github.com/limeflash/quipu-embed/go"
	"github.com/limeflash/quipu-embed/go/embedtest"
)

func at(moment string) time.Time {
	parsed, err := time.Parse(time.RFC3339, moment)
	if err != nil {
		panic(err)
	}
	return parsed
}

func ask(from, to string, by quipuembed.By) quipuembed.Period {
	return quipuembed.Period{From: from, To: to, By: by}
}

func column[T any](series []quipuembed.Point, of func(quipuembed.Point) T) []T {
	list := make([]T, len(series))
	for i, point := range series {
		list[i] = of(point)
	}
	return list
}

func dayOf(point quipuembed.Point) string   { return point.Day }
func monthOf(point quipuembed.Point) string { return point.Month }

func TestCountersFallOnTheDayOfTheTimeZone(t *testing.T) {
	berlin := must(time.LoadLocation("Europe/Berlin"))(t)
	f := newFixture(t, func(c *config) { c.Location = berlin })
	// Around the clock going forward in spring and back in autumn.
	for _, moment := range []string{
		"2026-03-28T22:30:00Z", "2026-03-28T23:30:00Z", "2026-03-29T22:30:00Z",
		"2026-10-25T22:30:00Z", "2026-10-25T23:30:00Z",
	} {
		f.clock.Set(at(moment))
		f.user.Recall(bg, "Кино")
	}
	answers := func(from, to string) []int64 {
		t.Helper()
		stats := must(f.user.Stats(bg, ask(from, to, "")))(t)
		return column(stats.Series, func(point quipuembed.Point) int64 { return point.Answers })
	}
	if got := answers("2026-03-28", "2026-03-30"); !slices.Equal(got, []int64{1, 1, 1}) {
		t.Fatalf("spring %v", got)
	}
	if got := answers("2026-10-25", "2026-10-26"); !slices.Equal(got, []int64{1, 1}) {
		t.Fatalf("autumn %v", got)
	}
}

func TestAPersonSeesThePeriodTheOneBeforeMonthsAndTheNotes(t *testing.T) {
	f := newFixture(t, withScript(
		answer(adds("Не любит ужасы", "Ужасы не люблю"), adds("Reads poetry", "I read poetry")),
		answer(change{"do": "replace", "id": 1, "text": "Теперь любит ужасы", "quote": "Полюбил ужасы"}),
	))
	f.clock.Set(at("2026-03-31T12:00:00Z"))
	learn(f.user, "Ужасы не люблю. I read poetry.")
	f.clock.Set(at("2026-04-01T12:00:00Z"))
	learn(f.user, "Полюбил ужасы")

	stats := must(f.user.Stats(bg, ask("2026-04-01", "2026-05-31", quipuembed.ByMonth)))(t)
	replaced := column(stats.Series, func(point quipuembed.Point) int64 { return point.Replaced })
	added := column(stats.Series, func(point quipuembed.Point) int64 { return point.Added })
	if !slices.Equal(column(stats.Series, monthOf), []string{"2026-04", "2026-05"}) ||
		!slices.Equal(replaced, []int64{1, 0}) || !slices.Equal(added, []int64{0, 0}) {
		t.Fatalf("series %+v", stats.Series)
	}
	if stats.Totals.Learns != 1 || stats.Previous.Learns != 1 || stats.Previous.Added != 2 ||
		stats.Totals.People != 0 || stats.By != quipuembed.ByMonth {
		t.Fatalf("stats %+v", stats)
	}
	want := quipuembed.NotesSummary{Total: 2, Groups: map[string]int{"": 2}}
	if !reflect.DeepEqual(stats.Notes, want) {
		t.Fatalf("notes %+v", stats.Notes)
	}
	if len(stats.Changed) != 1 || *stats.Changed[0].Before != "Не любит ужасы" {
		t.Fatalf("changed %+v", stats.Changed)
	}
}

func TestOnlyTheLatestTenChangedNotesNewestFirst(t *testing.T) {
	notes := make([]string, 12)
	for i := range notes {
		// The order of the ids is not the order of the changes.
		changed := 1000 + (i*5)%12
		notes[i] = strings.NewReplacer("ID", string(rune('a'+i))).Replace(
			`{"id":1,"text":"ID","group":"g","person":"","source":"model","from":"","quote":"",` +
				`"before":"old","beforeFrom":"","message":"","created":1,"changed":CHANGED}`)
		notes[i] = strings.Replace(notes[i], "CHANGED", string(must(json.Marshal(changed))(t)), 1)
	}
	record := `{"v":1,"notes":[` + strings.Join(notes, ",") + `]}`
	f := newFixture(t, func(c *config) {
		c.call = fits(func(context.Context, []byte) ([]byte, error) {
			return []byte(`{"ok":true,"state":` + record + `}`), nil
		})
	})
	must(f.store.Save(bg, "reader", record, 0, time.Time{}))(t)
	stats := must(f.user.Stats(bg, ask("2026-01-01", "2026-01-01", "")))(t)
	var got []int64
	for _, note := range stats.Changed {
		got = append(got, note.Changed)
	}
	if !slices.Equal(got, []int64{1011, 1010, 1009, 1008, 1007, 1006, 1005, 1004, 1003, 1002}) {
		t.Fatalf("changed %v", got)
	}
}

func TestTheOwnerSeesPeopleAndRates(t *testing.T) {
	f := newFixture(t, withReplies(
		embedtest.Reply{Text: answer(adds("Loves westerns", "I love westerns"))},
		embedtest.Reply{Err: errDown},
	))
	period := ask("2026-05-10", "2026-05-11", "")
	nothing := must(f.memory.Admin.Stats(bg, period))(t)
	if nothing.Rates != (quipuembed.Rates{}) || nothing.Totals.People != 0 || len(nothing.Series) != 2 ||
		nothing.Totals.Failed == nil {
		t.Fatalf("nothing %+v", nothing)
	}

	first, second := f.person(t, "first"), f.person(t, "second")
	changes := learn(first, "I love westerns").Changes
	learn(second, "A book")
	first.Recall(bg, "Film")
	second.Recall(bg, "Film")
	must(first.Undo(bg, numbers(changes)))(t)
	f.clock.Advance(day)
	first.Recall(bg, "Film")

	stats := must(f.memory.Admin.Stats(bg, period))(t)
	people := column(stats.Series, func(point quipuembed.Point) int { return point.People })
	failed := column(stats.Series, func(point quipuembed.Point) int64 {
		count, shown := point.Failed[quipuembed.CodeModel]
		if !shown {
			t.Error("an empty counter is not shown")
		}
		return count
	})
	if !slices.Equal(people, []int{2, 1}) || !slices.Equal(failed, []int64{1, 0}) {
		t.Fatalf("people %v, failed %v", people, failed)
	}
	if stats.Totals.People != 2 || stats.Previous.People != 0 ||
		stats.Previous.Failed[quipuembed.CodeModel] != 0 {
		t.Fatalf("stats %+v", stats)
	}
	third, one, fifth := 1.0/3, 1.0, 1.0/5
	want := quipuembed.Rates{WithMemory: &third, Undone: &one, Failed: &fifth}
	if !reflect.DeepEqual(stats.Rates, want) {
		t.Fatalf("rates %v %v %v", stats.Rates.WithMemory, stats.Rates.Undone, stats.Rates.Failed)
	}
}

func TestStatisticsHaveTheNamesOfJavaScript(t *testing.T) {
	f := newFixture(t)
	f.clock.Set(at("2026-05-10T12:00:00Z"))
	stats := must(f.user.Stats(bg, ask("2026-05-10", "2026-05-10", "")))(t)
	got := string(must(json.Marshal(stats))(t))
	zeros := `"answers":0,"withMemory":0,"added":0,"replaced":0,"removed":0,"undone":0,"edited":0,` +
		`"tokensIn":0,"tokensOut":0,"recallMs":0,"learnMs":0,"learns":0,"turnedOn":0,"turnedOff":0,` +
		`"failed":{}`
	want := `{"from":"2026-05-10","to":"2026-05-10","by":"day","totals":{` + zeros + `},"previous":{` +
		zeros + `},"series":[{"day":"2026-05-10",` + zeros + `}],"notes":{"total":0,"groups":{}},"changed":[]}`
	if got != want {
		t.Fatalf("\n got: %s\nwant: %s", got, want)
	}
}

func TestPreviousPeriodsAndMonthsAcrossYears(t *testing.T) {
	store := hooked()
	var queries []quipuembed.CountsQuery
	store.counts = func(_ context.Context, query quipuembed.CountsQuery) ([]quipuembed.CounterRow, error) {
		queries = append(queries, query)
		return nil, nil
	}
	f := newFixture(t, withStore(store))
	must(f.user.Stats(bg, ask("2026-03-01", "2026-03-31", "")))(t)
	want := []quipuembed.CountsQuery{
		{User: "reader", From: "2026-03-01", To: "2026-03-31"},
		{User: "reader", From: "2026-01-29", To: "2026-02-28"},
	}
	if !slices.Equal(queries, want) {
		t.Fatalf("queries %+v", queries)
	}
	queries = nil
	owner := must(f.memory.Admin.Stats(bg, ask("2026-11-30", "2027-02-01", quipuembed.ByMonth)))(t)
	months := column(owner.Series, monthOf)
	if !slices.Equal(months, []string{"2026-11", "2026-12", "2027-01", "2027-02"}) || queries[0].User != "" {
		t.Fatalf("months %v, queries %+v", months, queries)
	}
	// Longer than a Duration can say.
	queries = nil
	must(f.user.Stats(bg, ask("2000-01-01", "2399-12-31", quipuembed.ByMonth)))(t)
	if queries[1].From != "1600-01-01" || queries[1].To != "1999-12-31" {
		t.Fatalf("queries %+v", queries)
	}
}

func TestAWrongPeriodSaysWhy(t *testing.T) {
	store := hooked()
	store.counts = func(context.Context, quipuembed.CountsQuery) ([]quipuembed.CounterRow, error) {
		t.Error("the store was asked")
		return nil, nil
	}
	f := newFixture(t, withStore(store))
	for _, c := range []struct {
		period quipuembed.Period
		why    string
	}{
		{quipuembed.Period{}, "empty"},
		{ask("", "2026-01-01", ""), "empty"},
		{ask("2026-01-02", "2026-01-01", ""), "after"},
		{ask("2026-02-30", "2026-03-01", ""), "YYYY-MM-DD"},
		{ask("2026-1-1", "2026-03-01", ""), "YYYY-MM-DD"},
		{ask("2026-01-01", "2026-03-01 ", ""), "YYYY-MM-DD"},
		{ask("2026-01-01", "2026-01-02", "week"), `"day" or "month"`},
		{ask("2025-01-01", "2026-02-05", ""), "400 days"},
	} {
		_, personErr := f.user.Stats(bg, c.period)
		_, ownerErr := f.memory.Admin.Stats(bg, c.period)
		for _, err := range []error{personErr, ownerErr} {
			wantCode(t, err, quipuembed.CodeInput)
			if !strings.Contains(err.Error(), c.why) {
				t.Errorf("%+v: %v", c.period, err)
			}
		}
	}
}

func TestTheLongestPeriods(t *testing.T) {
	f := newFixture(t)
	longest := must(f.user.Stats(bg, ask("2025-01-01", "2026-02-04", quipuembed.ByDay)))(t)
	byMonth := must(f.user.Stats(bg, ask("2025-01-01", "2026-02-05", quipuembed.ByMonth)))(t)
	if len(longest.Series) != 400 || len(byMonth.Series) != 14 {
		t.Fatalf("%d days, %d months", len(longest.Series), len(byMonth.Series))
	}
	if days := column(longest.Series, dayOf); days[0] != "2025-01-01" || days[399] != "2026-02-04" {
		t.Fatalf("days %v", days)
	}
}

func TestStatisticsFailWhenTheStoreDoes(t *testing.T) {
	store := hooked()
	store.counts = func(context.Context, quipuembed.CountsQuery) ([]quipuembed.CounterRow, error) {
		return nil, errDown
	}
	f := newFixture(t, withStore(store))
	_, err := f.user.Stats(bg, ask("2026-01-01", "2026-01-01", ""))
	wantCode(t, err, quipuembed.CodeStore)
	_, err = f.memory.Admin.Stats(bg, ask("2026-01-01", "2026-01-01", ""))
	wantCode(t, err, quipuembed.CodeStore)
}
