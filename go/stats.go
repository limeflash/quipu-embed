// Periods and counters. A day is a calendar day written YYYY-MM-DD; arithmetic on days is done in
// UTC, where every day has the same length.
package quipuembed

import (
	"context"
	"slices"
	"strconv"
	"strings"
	"time"
)

const (
	dayLayout     = "2006-01-02"
	monthLayout   = "2006-01"
	longestByDay  = 400
	latestChanged = 10
)

type span struct{ from, to time.Time }

func (s span) days() int {
	// Not Sub: a Duration ends at 292 years.
	return int((s.to.Unix()-s.from.Unix())/(24*60*60)) + 1
}

// previous is the period of the same number of days that ends the day before.
func (s span) previous() span {
	to := s.from.AddDate(0, 0, -1)
	return span{to.AddDate(0, 0, 1-s.days()), to}
}

func (s span) query(user string) CountsQuery {
	return CountsQuery{User: user, From: s.from.Format(dayLayout), To: s.to.Format(dayLayout)}
}

// keys are the days or the months of the period, each once.
func (s span) keys(by By) []string {
	var keys []string
	if by == ByMonth {
		first := time.Date(s.from.Year(), s.from.Month(), 1, 0, 0, 0, 0, time.UTC)
		for month := first; !month.After(s.to); month = month.AddDate(0, 1, 0) {
			keys = append(keys, month.Format(monthLayout))
		}
		return keys
	}
	for day := s.from; !day.After(s.to); day = day.AddDate(0, 0, 1) {
		keys = append(keys, day.Format(dayLayout))
	}
	return keys
}

// readDay accepts an existing day written exactly YYYY-MM-DD.
func readDay(text string) (time.Time, bool) {
	day, err := time.Parse(dayLayout, text)
	return day, err == nil && day.Format(dayLayout) == text
}

func readPeriod(period Period) (span, By, error) {
	var none span
	if period.From == "" || period.To == "" {
		return none, "", badInput("the period is empty: from and to are required")
	}
	from, fromOK := readDay(period.From)
	to, toOK := readDay(period.To)
	if !fromOK || !toOK {
		return none, "", badInput("from and to must be dates written YYYY-MM-DD")
	}
	by := period.By
	if by == "" {
		by = ByDay
	}
	if by != ByDay && by != ByMonth {
		return none, "", badInput(`by must be "day" or "month"`)
	}
	if from.After(to) {
		return none, "", badInput("from is after to")
	}
	read := span{from, to}
	if by == ByDay && read.days() > longestByDay {
		return none, "", badInput("a period by day is at most " + strconv.Itoa(longestByDay) +
			` days; use by "month"`)
	}
	return read, by, nil
}

// counter is the field of a fixed counter, nil for another name.
func (t *Totals) counter(name string) *int64 {
	switch name {
	case "answers":
		return &t.Answers
	case "withMemory":
		return &t.WithMemory
	case "added":
		return &t.Added
	case "replaced":
		return &t.Replaced
	case "removed":
		return &t.Removed
	case "undone":
		return &t.Undone
	case "edited":
		return &t.Edited
	case "tokensIn":
		return &t.TokensIn
	case "tokensOut":
		return &t.TokensOut
	case "recallMs":
		return &t.RecallMs
	case "learnMs":
		return &t.LearnMs
	case "learns":
		return &t.Learns
	case "turnedOn":
		return &t.TurnedOn
	case "turnedOff":
		return &t.TurnedOff
	}
	return nil
}

// sumRows adds up rows. Every code of failed is shown, so that the empty ones are zeros.
func sumRows(rows []CounterRow, failed []Code, owner bool) Totals {
	totals := Totals{Failed: map[Code]int64{}}
	for _, code := range failed {
		totals.Failed[code] = 0
	}
	people := map[string]bool{}
	for _, row := range rows {
		people[row.User] = true
		for name, value := range row.Counters {
			if field := totals.counter(name); field != nil {
				*field += value
			} else if code, ok := strings.CutPrefix(name, failedPrefix); ok {
				totals.Failed[Code(code)] += value
			}
		}
	}
	if owner {
		totals.People = len(people)
	}
	return totals
}

func failedCodes(lists ...[]CounterRow) []Code {
	var codes []Code
	for _, rows := range lists {
		for _, row := range rows {
			for name := range row.Counters {
				if code, ok := strings.CutPrefix(name, failedPrefix); ok {
					codes = append(codes, Code(code))
				}
			}
		}
	}
	slices.Sort(codes)
	return slices.Compact(codes)
}

func summarize(rows, earlier []CounterRow, period span, by By, owner bool) Summary {
	failed := failedCodes(rows, earlier)
	keys := period.keys(by)
	buckets := make(map[string][]CounterRow, len(keys))
	for _, row := range rows {
		key := row.Day
		if by == ByMonth && len(key) > len(monthLayout) {
			key = key[:len(monthLayout)]
		}
		buckets[key] = append(buckets[key], row)
	}
	series := make([]Point, len(keys))
	for i, key := range keys {
		series[i].Totals = sumRows(buckets[key], failed, owner)
		if by == ByMonth {
			series[i].Month = key
		} else {
			series[i].Day = key
		}
	}
	query := period.query("")
	return Summary{
		From:     query.From,
		To:       query.To,
		By:       by,
		Totals:   sumRows(rows, failed, owner),
		Previous: sumRows(earlier, failed, owner),
		Series:   series,
	}
}

func rate(part, whole int64) *float64 {
	if whole <= 0 {
		return nil
	}
	share := float64(part) / float64(whole)
	return &share
}

func ratesOf(totals Totals) Rates {
	var failed int64
	for _, count := range totals.Failed {
		failed += count
	}
	return Rates{
		WithMemory: rate(totals.WithMemory, totals.Answers),
		Undone:     rate(totals.Undone, totals.Added+totals.Replaced+totals.Removed),
		Failed:     rate(failed, totals.Learns+totals.Answers),
	}
}

// describeNotes is what the statistics of a person say about the notes themselves.
func describeNotes(notes []Note) (NotesSummary, []Note) {
	summary := NotesSummary{Total: len(notes), Groups: map[string]int{}}
	changed := []Note{}
	for _, note := range notes {
		summary.Groups[note.Group]++
		if note.Before != nil {
			changed = append(changed, note)
		}
	}
	slices.SortStableFunc(changed, func(first, second Note) int {
		return int(min(max(second.Changed-first.Changed, -1), 1))
	})
	return summary, changed[:min(len(changed), latestChanged)]
}

// counted gives the counters of a period and of the one before it; an empty user is everybody.
func (m *Memory) counted(ctx context.Context, user string, asked Period) (Summary, error) {
	period, by, err := readPeriod(asked)
	if err != nil {
		return Summary{}, err
	}
	var rows [2][]CounterRow
	for i, part := range []span{period, period.previous()} {
		query := part.query(user)
		rows[i], err = guard(ctx, CodeStore, func() ([]CounterRow, error) {
			return m.store.Counts(ctx, query)
		})
		if err != nil {
			return Summary{}, err
		}
	}
	return summarize(rows[0], rows[1], period, by, user == ""), nil
}

// Stats gives the numbers of one person, ready to draw.
func (u *UserMemory) Stats(ctx context.Context, period Period) (PersonStats, error) {
	summary, err := u.memory.counted(ctx, u.id, period)
	if err != nil {
		return PersonStats{}, err
	}
	notes, err := u.memory.notes(ctx, u.id)
	if err != nil {
		return PersonStats{}, err
	}
	stats := PersonStats{Summary: summary}
	stats.Notes, stats.Changed = describeNotes(notes)
	return stats, nil
}

// Stats gives the numbers of everybody together.
func (a Admin) Stats(ctx context.Context, period Period) (OwnerStats, error) {
	summary, err := a.memory.counted(ctx, "", period)
	if err != nil {
		return OwnerStats{}, err
	}
	return OwnerStats{Summary: summary, Rates: ratesOf(summary.Totals)}, nil
}
