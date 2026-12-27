// Package embedtest is a store in memory and a scripted model: the real rules of the memory with
// no key and no network.
package embedtest

import (
	"cmp"
	"context"
	"maps"
	"slices"
	"sync"
	"time"

	quipuembed "github.com/limeflash/quipu-embed/go"
)

type record struct {
	data    string
	rev     int64
	purgeAt time.Time
}

type day struct{ user, day string }

// Store keeps records and counters in memory. It is safe for concurrent use and ignores the
// contexts it is given: nothing in it waits.
type Store struct {
	mu      sync.Mutex
	records map[string]record
	rows    map[day]map[string]int64
	// Never reused, so that a record made again is not taken for the old one.
	revision int64
}

var _ quipuembed.Store = (*Store)(nil)

// NewStore makes an empty store.
func NewStore() *Store {
	return &Store{records: map[string]record{}, rows: map[day]map[string]int64{}}
}

// Load gives the record of a person, nil when there is none.
func (s *Store) Load(_ context.Context, user string) (*quipuembed.Record, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	found, ok := s.records[user]
	if !ok {
		return nil, nil
	}
	return &quipuembed.Record{Data: found.data, Rev: found.rev}, nil
}

// Save writes the record when its revision is still rev.
func (s *Store) Save(
	_ context.Context, user, data string, rev int64, purgeAt time.Time,
) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.records[user].rev != rev {
		return false, nil
	}
	s.revision++
	s.records[user] = record{data, s.revision, purgeAt}
	return true, nil
}

// Due gives the people whose records are due, the oldest first.
func (s *Store) Due(_ context.Context, now time.Time, limit int) ([]string, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	var due []string
	for user, found := range s.records {
		if !found.purgeAt.IsZero() && !found.purgeAt.After(now) {
			due = append(due, user)
		}
	}
	slices.SortFunc(due, func(first, second string) int {
		return cmp.Or(s.records[first].purgeAt.Compare(s.records[second].purgeAt),
			cmp.Compare(first, second))
	})
	return due[:max(0, min(limit, len(due)))], nil
}

// Count adds to the counters of a person's day.
func (s *Store) Count(_ context.Context, user, on string, counters map[string]int64) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	row := s.rows[day{user, on}]
	if row == nil {
		row = map[string]int64{}
		s.rows[day{user, on}] = row
	}
	for name, value := range counters {
		row[name] += value
	}
	return nil
}

// Counts gives copies of the rows that match, ordered by day and person.
func (s *Store) Counts(
	_ context.Context, query quipuembed.CountsQuery,
) ([]quipuembed.CounterRow, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	var rows []quipuembed.CounterRow
	for key, counters := range s.rows {
		if (query.User == "" || key.user == query.User) && key.day >= query.From && key.day <= query.To {
			rows = append(rows, quipuembed.CounterRow{
				User: key.user, Day: key.day, Counters: maps.Clone(counters),
			})
		}
	}
	slices.SortFunc(rows, func(first, second quipuembed.CounterRow) int {
		return cmp.Or(cmp.Compare(first.Day, second.Day), cmp.Compare(first.User, second.User))
	})
	return rows, nil
}

// Forget removes the record and the counters of a person.
func (s *Store) Forget(_ context.Context, user string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.records, user)
	for key := range s.rows {
		if key.user == user {
			delete(s.rows, key)
		}
	}
	return nil
}
