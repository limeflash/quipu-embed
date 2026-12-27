// What the tests from outside the package need of its inside.
package quipuembed

import (
	"context"
	"os"
	"sync"
	"testing"
	"time"
)

// CallFunc stands in for the core of a Memory.
type CallFunc func(ctx context.Context, request []byte) ([]byte, error)

func (f CallFunc) call(ctx context.Context, request []byte, _ time.Duration) ([]byte, error) {
	return f(ctx, request)
}

func (CallFunc) close() error { return nil }

// NewWithCall makes a Memory whose core is call.
func NewWithCall(options Options, call CallFunc) (*Memory, error) {
	return newMemory(options, call)
}

var readWasm = sync.OnceValues(func() ([]byte, error) {
	path := os.Getenv("QUIPU_EMBED_WASM")
	if path == "" {
		path = "../target/wasm32-unknown-unknown/release/quipu_embed.wasm"
	}
	return os.ReadFile(path)
})

// WasmBytes is the real core. Without it a test is skipped, but not in CI.
func WasmBytes(tb testing.TB) []byte {
	tb.Helper()
	wasm, err := readWasm()
	if err != nil {
		if os.Getenv("CI") != "" {
			tb.Fatalf("build the core first: %v", err)
		}
		tb.Skipf("build the core first: %v", err)
	}
	return wasm
}

// Wasm is a real core of its own, to share between tests or to look at its memory.
type Wasm struct{ core *wasmCore }

// NewWasm makes a core of these bytes.
func NewWasm(wasm []byte) Wasm { return Wasm{newWasmCore(wasm)} }

// Call makes one call of the core.
func (w Wasm) Call(ctx context.Context, request []byte) ([]byte, error) {
	return w.core.call(ctx, request, importLimit)
}

// Close frees the core.
func (w Wasm) Close() error { return w.core.close() }

// HungCall is a core that never returns, whatever it is asked, and gives up a call after limit.
func HungCall(tb testing.TB, limit time.Duration) CallFunc {
	stuck := newWasmCore(counting(2))
	tb.Cleanup(func() { _ = stuck.close() })
	return func(ctx context.Context, _ []byte) ([]byte, error) {
		return stuck.call(ctx, forever, limit)
	}
}

// MemoryKiB is the memory of the largest idle instance.
func (w Wasm) MemoryKiB() float64 {
	w.core.mu.Lock()
	defer w.core.mu.Unlock()
	var largest uint32
	for _, idle := range w.core.idle {
		largest = max(largest, idle.module.ExportedMemory("memory").Size())
	}
	return float64(largest) / 1024
}
