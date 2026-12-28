// What an app sees of a core that does not return: see hang_test.go.
package quipuembed_test

import (
	"bytes"
	"context"
	"testing"
	"time"

	quipuembed "github.com/limeflash/quipu-embed/go"
)

// stuckOn is the real core for all but one operation, which goes to a core that never returns
// while *operation names it.
func stuckOn(t *testing.T, operation *string, limit time.Duration) quipuembed.CallFunc {
	real, stuck := realCall(t), quipuembed.HungCall(t, limit)
	return func(ctx context.Context, request []byte) ([]byte, error) {
		if *operation != "" && bytes.Contains(request, []byte(`"do":"`+*operation+`"`)) {
			return stuck(ctx, request)
		}
		return real(ctx, request)
	}
}

func TestAHungCoreLeavesTheRecordAsItWas(t *testing.T) {
	quipuembed.WasmBytes(t) // skipped here, not in the children
	quipuembed.Alone(t, func(t *testing.T) {
		var down string
		store := hooked()
		saves := countSaves(store)
		poetry := answer(adds("Читает стихи", "Читаю стихи"))
		f := newFixture(t, withStore(store), withScript(poetry, poetry),
			withCall(stuckOn(t, &down, 300*time.Millisecond)))
		addByHand(t, f.user, "Любит кино")
		record := func() quipuembed.Record {
			t.Helper()
			return *must(store.Load(bg, "reader"))(t)
		}
		before, saved := record(), saves()
		unchanged := func(err error) {
			t.Helper()
			wantCode(t, err, quipuembed.CodeCore)
			if saves() != saved || record() != before {
				t.Fatalf("%d saves, record %+v", saves()-saved, record())
			}
		}
		notes := named("Пьёт чай")

		down = "apply"
		unchanged(learn(f.user, "Читаю стихи").Err)
		imports := !lacksImport(t) // an earlier core has none
		if imports {
			down = "import"
			_, err := f.user.Notes.Import(bg, notes, quipuembed.ImportOptions{})
			unchanged(err)
		}

		down = ""
		if learned := learn(f.user, "Читаю стихи"); learned.Err != nil || len(learned.Changes) != 1 {
			t.Fatalf("learned %+v", learned)
		}
		if imports {
			wantResults(t, must(f.user.Notes.Import(bg, notes, quipuembed.ImportOptions{}))(t), took(3))
		}
	})
}

func TestRecallDoesNotWaitForAHungCore(t *testing.T) {
	quipuembed.WasmBytes(t)
	quipuembed.Alone(t, func(t *testing.T) {
		var down string
		f := newFixture(t,
			withLimits(quipuembed.Limits{Recall: 200 * time.Millisecond}),
			withCall(stuckOn(t, &down, 1500*time.Millisecond)))
		addByHand(t, f.user, "Любит кино")
		down = "recall"
		began := time.Now()
		result := f.user.Recall(bg, "Кино")
		took := time.Since(began)
		wantContext(t, result.Err, quipuembed.CodeTimeout, context.DeadlineExceeded)
		if result.Block != "" || took > 1200*time.Millisecond {
			t.Fatalf("after %v, block %q", took, result.Block)
		}
	})
}
