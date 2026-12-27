package quipuembed_test

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"
	"testing"
	"time"

	quipuembed "github.com/limeflash/quipu-embed/go"
	"github.com/limeflash/quipu-embed/go/embedtest"
)

var sizes = []struct{ notes, characters int }{{20, 60}, {100, 100}, {200, 60}, {200, 400}}

// cyrillic is a note of this many characters, different for each number.
func cyrillic(number, characters int) string {
	text := []rune(fmt.Sprintf("Заметка %d: ", number) +
		strings.Repeat("любит старые фильмы и длинные прогулки по вечерам, ", characters/40+1))
	return strings.TrimSpace(string(text[:characters]))
}

// filled is a core and a store with a record of this many notes, written by the core.
func filled(b *testing.B, notes, characters int) (quipuembed.Wasm, *embedtest.Store, string) {
	b.Helper()
	core := quipuembed.NewWasm(quipuembed.WasmBytes(b))
	b.Cleanup(func() { check(b, core.Close()) })
	record := json.RawMessage("null")
	for i := range notes {
		request := must(json.Marshal(map[string]any{
			"do": "add", "state": record, "now": start.UnixMilli(), "text": cyrillic(i, characters),
		}))(b)
		var reply struct {
			OK    bool            `json:"ok"`
			State json.RawMessage `json:"state"`
		}
		check(b, json.Unmarshal(must(core.Call(bg, request))(b), &reply))
		if !reply.OK {
			b.Fatalf("note %d was not added", i)
		}
		record = reply.State
	}
	store := embedtest.NewStore()
	must(store.Save(bg, "reader", string(record), 0, time.Time{}))(b)
	return core, store, string(record)
}

// BenchmarkLoad is what the first call of a Memory costs: compiling the core and one call.
func BenchmarkLoad(b *testing.B) {
	wasm := quipuembed.WasmBytes(b)
	store, model := embedtest.NewStore(), embedtest.NewModel().Ask
	for b.Loop() {
		memory := must(quipuembed.New(quipuembed.Options{Wasm: wasm, Store: store, Model: model}))(b)
		if memory.Asks(bg, "Запомни: я читаю") != quipuembed.AskedRemember {
			b.Fatal("no answer")
		}
		check(b, memory.Close())
	}
}

// BenchmarkRecall is a whole Recall over a store in memory.
func BenchmarkRecall(b *testing.B) {
	for _, size := range sizes {
		b.Run(fmt.Sprintf("%dx%d", size.notes, size.characters), func(b *testing.B) {
			core, store, record := filled(b, size.notes, size.characters)
			memory := must(quipuembed.NewWithCall(quipuembed.Options{
				Store: store, Model: embedtest.NewModel().Ask,
				Now:    func() time.Time { return start },
				Limits: quipuembed.Limits{Recall: time.Minute},
			}, core.Call))(b)
			user := must(memory.ForUser("reader"))(b)
			for b.Loop() {
				result := user.Recall(context.Background(), "Какие фильмы посмотреть вечером?")
				if result.Err != nil || result.Total != size.notes {
					b.Fatalf("result %+v", result)
				}
			}
			b.ReportMetric(float64(len(record))/1024, "record-KiB")
			b.ReportMetric(core.MemoryKiB(), "wasm-KiB")
		})
	}
}

// BenchmarkApply is the call of the core that writes: it reads the record twice.
func BenchmarkApply(b *testing.B) {
	for _, size := range sizes {
		b.Run(fmt.Sprintf("%dx%d", size.notes, size.characters), func(b *testing.B) {
			core, _, record := filled(b, size.notes, size.characters)
			request := must(json.Marshal(map[string]any{
				"do": "apply", "state": json.RawMessage(record), "seen": json.RawMessage(record),
				"now": start.UnixMilli(), "message": "Теперь я люблю только новые фильмы.",
				"answer": answer(change{"do": "replace", "id": 1, "text": "Любит только новые фильмы",
					"quote": "люблю только новые фильмы"}),
			}))(b)
			for b.Loop() {
				reply := must(core.Call(bg, request))(b)
				if !strings.Contains(string(reply[:40]), `"ok":true`) {
					b.Fatalf("reply %s", reply[:40])
				}
			}
			b.ReportMetric(float64(len(request))/1024, "request-KiB")
			b.ReportMetric(core.MemoryKiB(), "wasm-KiB")
		})
	}
}

// fixedStore gives the same record to every Load, none when it is empty, and takes every Save, so
// that each iteration of a benchmark starts from the same place.
func fixedStore(record string) *hooks {
	store := hooked()
	store.load = func(context.Context, string) (*quipuembed.Record, error) {
		if record == "" {
			return nil, nil
		}
		return &quipuembed.Record{Data: record, Rev: 1}, nil
	}
	store.save = func(context.Context, string, string, int64, time.Time) (bool, error) {
		return true, nil
	}
	return store
}

// BenchmarkLearn is a whole Learn over a store in memory: the model proposes to replace one note.
func BenchmarkLearn(b *testing.B) {
	for _, size := range []struct{ notes, characters int }{{200, 60}, {200, 400}} {
		b.Run(fmt.Sprintf("%dx%d", size.notes, size.characters), func(b *testing.B) {
			core, _, record := filled(b, size.notes, size.characters)
			reply := answer(change{"do": "replace", "id": 1, "text": "Любит только новые фильмы",
				"quote": "люблю только новые фильмы"})
			memory := must(quipuembed.NewWithCall(quipuembed.Options{
				Store: fixedStore(record),
				Model: func(context.Context, quipuembed.ModelRequest) (quipuembed.ModelReply, error) {
					return quipuembed.ModelReply{Text: reply}, nil
				},
				Now:    func() time.Time { return start },
				Limits: quipuembed.Limits{Learn: time.Minute},
			}, core.Call))(b)
			user := must(memory.ForUser("reader"))(b)
			for b.Loop() {
				result := learn(user, "Теперь я люблю только новые фильмы.")
				if result.Err != nil || len(result.Changes) != 1 {
					b.Fatalf("result %+v", result)
				}
			}
			b.ReportMetric(float64(len(record))/1024, "record-KiB")
			b.ReportMetric(core.MemoryKiB(), "wasm-KiB")
		})
	}
}

// BenchmarkImport is an Import of 200 notes into an empty record.
func BenchmarkImport(b *testing.B) {
	for _, characters := range []int{60, 400} {
		b.Run(fmt.Sprintf("200x%d", characters), func(b *testing.B) {
			core := quipuembed.NewWasm(quipuembed.WasmBytes(b))
			b.Cleanup(func() { check(b, core.Close()) })
			notes := make([]quipuembed.ImportNote, 200)
			for i := range notes {
				notes[i].Text = cyrillic(i, characters)
			}
			memory := must(quipuembed.NewWithCall(quipuembed.Options{
				Store: fixedStore(""), Model: embedtest.NewModel().Ask,
				Now: func() time.Time { return start },
			}, core.Call))(b)
			user := must(memory.ForUser("reader"))(b)
			for b.Loop() {
				results := must(user.Notes.Import(bg, notes, quipuembed.ImportOptions{}))(b)
				if len(results) != len(notes) || results[len(results)-1].ID != int64(len(notes)) {
					b.Fatalf("results %+v", results)
				}
			}
			b.ReportMetric(core.MemoryKiB(), "wasm-KiB")
		})
	}
}
