package quipuembed

import (
	"context"
	"time"
)

// Rules belong to the app: what to remember and how to write it down.
type Rules struct {
	Remember string  `json:"remember,omitempty"`
	Skip     string  `json:"skip,omitempty"`
	Wording  string  `json:"wording,omitempty"` // how notes address the person
	Groups   []Group `json:"groups,omitempty"`
	Fallback string  `json:"fallback,omitempty"` // the group of a note with an unknown or missing group
}

// Group is a kind of note.
type Group struct {
	ID    string `json:"id"`
	About string `json:"about"`
}

// Person is somebody a note may be about.
type Person struct {
	ID   string `json:"id"`
	Name string `json:"name"`
}

// Record is the stored state of one person.
type Record struct {
	Data string // an opaque string: encryption is the business of the store
	// Not zero, another one after every save. A record made again after Forget never has one that an
	// earlier record had: without that, notes can come back.
	Rev int64
}

// Store keeps the records and the counters of one app. It must be safe for concurrent use.
type Store interface {
	// Load gives nil, nil only when there is no record. A record that cannot be read or
	// decrypted is an error.
	Load(ctx context.Context, user string) (*Record, error)
	// Save writes the record that has the revision rev, zero for a new one. It gives false when
	// someone else wrote first. A zero purgeAt means there is nothing to purge. It must heed ctx: a
	// Save that goes on after ctx is done may write a note the caller was told is not there.
	Save(ctx context.Context, user, data string, rev int64, purgeAt time.Time) (bool, error)
	// Due gives at most limit people whose purgeAt has come, the oldest first.
	Due(ctx context.Context, now time.Time, limit int) ([]string, error)
	// Count adds to the counters of a person's day.
	Count(ctx context.Context, user, day string, counters map[string]int64) error
	// Counts gives the rows that match the query.
	Counts(ctx context.Context, query CountsQuery) ([]CounterRow, error)
	// Forget removes the record and the counters of a person.
	Forget(ctx context.Context, user string) error
}

// CountsQuery asks for the rows of the days From to To, both included, written YYYY-MM-DD.
type CountsQuery struct {
	User     string // empty: everybody
	From, To string
}

// CounterRow holds the counters of one person on one day.
type CounterRow struct {
	User, Day string
	Counters  map[string]int64
}

// Model makes one call of the app's model. It must be safe for concurrent use.
type Model func(ctx context.Context, request ModelRequest) (ModelReply, error)

// ModelRequest is what the model is asked.
type ModelRequest struct {
	UserID string // whose memory this is, so that an app can charge the right budget
	System string
	User   string
	// Schema is a JSON schema of the reply, for a model that can be held to one; empty with a core
	// before 0.4.0. Put it into the request as it is: the order of its fields matters.
	Schema string
}

// ModelReply is what the model said and what it cost.
type ModelReply struct {
	Text                string
	TokensIn, TokensOut int64
}

// Asked is what the person directly asks for in a message.
type Asked string

// The direct requests.
const (
	AskedNothing  Asked = ""
	AskedRemember Asked = "remember"
	AskedForget   Asked = "forget"
)

// Note is one thing remembered about a person. Times are in milliseconds since 1970.
type Note struct {
	ID         int64   `json:"id"`
	Text       string  `json:"text"`
	Group      string  `json:"group"`
	Person     string  `json:"person"`
	Source     string  `json:"source"` // "model" or "user"
	From       string  `json:"from"`   // the conversation the note came from
	Quote      string  `json:"quote"`
	Before     *string `json:"before"`     // the text before the model replaced it
	BeforeFrom string  `json:"beforeFrom"` // the conversation that text came from
	Message    string  `json:"message"`    // the fingerprint of the message behind the note
	Created    int64   `json:"created"`
	Changed    int64   `json:"changed"`
}

// Change is one thing that was done to the notes.
type Change struct {
	N      int64   `json:"n"`  // the number that Undo takes
	Do     string  `json:"do"` // "add", "replace" or "remove"
	ID     int64   `json:"id"`
	Text   string  `json:"text"` // for "remove", the text that was removed
	Group  string  `json:"group"`
	Before *string `json:"before"`
	By     string  `json:"by"` // "model" or "user"
}

// Refusal is a change of the model that was not made.
type Refusal struct {
	Index  int  `json:"index"` // its place in the answer of the model
	Reason Code `json:"reason"`
}

// UndoRefusal is a change that was not undone.
type UndoRefusal struct {
	N      int64 `json:"n"`
	Reason Code  `json:"reason"`
}

// UsedNote is a note given to the assistant.
type UsedNote struct {
	ID   int64  `json:"id"`
	Text string `json:"text"`
}

// RecallResult is what the assistant should know before it answers.
type RecallResult struct {
	Block string // the notes as text for the assistant, empty when there are none
	Used  []UsedNote
	Total int   // how many notes the person has
	Err   error // why the block is empty, when something went wrong
}

// LearnInput is one message of a person.
type LearnInput struct {
	Message string
	Before  string // the previous reply of the assistant, whole: the core uses its last 2000 characters
	From    string // the app's id of the conversation
	People  []Person
}

// LearnResult is what was remembered from a message.
type LearnResult struct {
	Changes []Change
	Refused []Refusal
	Asked   Asked
	Err     error
}

// UndoResult tells what was undone.
type UndoResult struct {
	Undone  []Change
	Refused []UndoRefusal
}

// AddOptions are the choices of Notes.Add.
type AddOptions struct {
	People []Person
	// NoModel: do not ask the model for the group and the person. The note is written by hand all the
	// same, so adding the text of a removed note again brings it back, as a new note. To move in
	// notes the app already has, use Import, which may be repeated.
	NoModel bool
}

// ImportNote is a note the app already has.
type ImportNote struct {
	Text, Group, Person string
	// Created is when it was made; zero: the date is not known, and it is now, as is a later one.
	// A time before 1970 is refused as CodeDate.
	Created time.Time
}

// ImportOptions are the choices of Notes.Import.
type ImportOptions struct {
	People []Person
}

// ImportResult is what became of one note of an import.
type ImportResult struct {
	ID     int64 `json:"id"`     // the new note, or the one that is there for CodeKnown; else zero
	Reason Code  `json:"reason"` // empty for a note that was taken
}

// EnabledOptions are the choices of SetEnabled.
type EnabledOptions struct {
	Clear bool // also remove every note
}

// PurgeResult tells what Purge did.
type PurgeResult struct {
	Cleaned, Failed int
	More            bool // records are still due
}

// By is the step of a series of statistics.
type By string

// The steps. The zero value means ByDay.
const (
	ByDay   By = "day"
	ByMonth By = "month"
)

// Period is the days From to To, both included, written YYYY-MM-DD.
type Period struct {
	From, To string
	By       By
}

// Totals are the counters of a period. They hold numbers only, never text.
type Totals struct {
	Answers    int64          `json:"answers"`
	WithMemory int64          `json:"withMemory"`
	Added      int64          `json:"added"`
	Replaced   int64          `json:"replaced"`
	Removed    int64          `json:"removed"`
	Undone     int64          `json:"undone"`
	Edited     int64          `json:"edited"`
	TokensIn   int64          `json:"tokensIn"`
	TokensOut  int64          `json:"tokensOut"`
	RecallMs   int64          `json:"recallMs"`
	LearnMs    int64          `json:"learnMs"`
	Learns     int64          `json:"learns"`
	TurnedOn   int64          `json:"turnedOn"`
	TurnedOff  int64          `json:"turnedOff"`
	People     int            `json:"people,omitempty"` // distinct people, for the owner only
	Failed     map[Code]int64 `json:"failed"`
}

// Point is one day or one month of a series.
type Point struct {
	Day   string `json:"day,omitempty"`
	Month string `json:"month,omitempty"`
	Totals
}

// Summary is a period, the one of the same length just before it, and the series of the period.
type Summary struct {
	From     string  `json:"from"`
	To       string  `json:"to"`
	By       By      `json:"by"`
	Totals   Totals  `json:"totals"`
	Previous Totals  `json:"previous"`
	Series   []Point `json:"series"`
}

// NotesSummary counts the notes of a person.
type NotesSummary struct {
	Total  int            `json:"total"`
	Groups map[string]int `json:"groups"`
}

// PersonStats are the statistics of one person.
type PersonStats struct {
	Summary
	Notes   NotesSummary `json:"notes"`
	Changed []Note       `json:"changed"` // the latest ten notes that have a Before
}

// Rates are shares of the period; nil when there is nothing to divide.
type Rates struct {
	WithMemory *float64 `json:"withMemory"`
	Undone     *float64 `json:"undone"`
	Failed     *float64 `json:"failed"`
}

// OwnerStats are the statistics of everybody together.
type OwnerStats struct {
	Summary
	Rates Rates `json:"rates"`
}

// nonNil gives an empty list where JavaScript gives [].
func nonNil[T any](list []T) []T {
	if list == nil {
		return []T{}
	}
	return list
}
