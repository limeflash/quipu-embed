// The core behind its interface, with modules assembled by hand for what the real one never does.
package quipuembed

import (
	"context"
	"encoding/binary"
	"errors"
	"runtime"
	"testing"
	"time"
)

var background = context.Background()

// section is a section of a module, or any thing that says its length first.
func section(id byte, content ...byte) []byte {
	return append(binary.AppendUvarint([]byte{id}, uint64(len(content))), content...)
}

func vector(items ...[]byte) []byte {
	out := []byte{byte(len(items))}
	for _, item := range items {
		out = append(out, item...)
	}
	return out
}

func name(text string, kind, index byte) []byte {
	return append(append([]byte{byte(len(text))}, text...), kind, index)
}

func body(code ...byte) []byte {
	code = append(append([]byte{0}, code...), 0x0b) // no locals, end
	return append([]byte{byte(len(code))}, code...)
}

const template = `{"ok":true,"n":0}`

// counting is a module with the exports of the core. Its qe_call replies with the number of calls
// its instance has had, traps on a request of one byte and never returns from one of three. With
// params wrong, qe_out takes one.
func counting(outType byte) []byte {
	module := []byte{0, 'a', 's', 'm', 1, 0, 0, 0}
	const i32 = 0x7f
	for _, part := range [][]byte{
		section(1, vector(
			[]byte{0x60, 1, i32, 1, i32},      // (i32) -> i32
			[]byte{0x60, 2, i32, i32, 1, i32}, // (i32, i32) -> i32
			[]byte{0x60, 0, 1, i32},           // () -> i32
		)...),
		section(3, 3, 0, 1, outType),
		section(5, 1, 0, 1),                  // one memory of one page
		section(6, 1, i32, 1, 0x41, 0, 0x0b), // a mutable global, zero
		section(7, vector(
			name("memory", 2, 0), name("qe_alloc", 0, 0), name("qe_call", 0, 1), name("qe_out", 0, 2),
		)...),
		section(10, vector(
			body(0x41, 0x80, 0x08), // qe_alloc: i32.const 1024
			body(
				0x20, 1, 0x41, 1, 0x46, 0x04, 0x40, 0x00, 0x0b, // a length of 1: unreachable
				0x20, 1, 0x41, 3, 0x46, 0x04, 0x40, // a length of 3:
				0x03, 0x40, 0x0c, 0, 0x0b, 0x0b, // loop, br 0, end, end
				0x23, 0, 0x41, 1, 0x6a, 0x24, 0, // the global, one more
				0x41, 15, 0x23, 0, 0x41, '0', 0x6a, 0x3a, 0, 0, // written where the 0 is
				0x41, byte(len(template)),
			),
			body(0x41, 0), // qe_out: the reply is at the start
		)...),
		section(11, append([]byte{1, 0, 0x41, 0, 0x0b, byte(len(template))}, template...)...),
	} {
		module = append(module, part...)
	}
	return module
}

// replying is a module whose reply is length bytes at offset, out of a memory that begins with
// data and is zeros after it.
func replying(offset, length []byte, data string) []byte {
	module := []byte{0, 'a', 's', 'm', 1, 0, 0, 0}
	const i32 = 0x7f
	for _, part := range [][]byte{
		section(1, vector(
			[]byte{0x60, 1, i32, 1, i32}, []byte{0x60, 2, i32, i32, 1, i32}, []byte{0x60, 0, 1, i32},
		)...),
		section(3, 3, 0, 1, 2),
		section(5, 1, 0, 1),
		section(7, vector(
			name("memory", 2, 0), name("qe_alloc", 0, 0), name("qe_call", 0, 1), name("qe_out", 0, 2),
		)...),
		section(10, vector(
			body(0x41, 0x80, 0x08),
			body(append([]byte{0x41}, length...)...),
			body(append([]byte{0x41}, offset...)...),
		)...),
		section(11, append([]byte{1, 0, 0x41, 0, 0x0b, byte(len(data))}, data...)...),
	} {
		module = append(module, part...)
	}
	return module
}

func wantCore(t *testing.T, err error) {
	t.Helper()
	var ours *Error
	if !errors.As(err, &ours) || ours.Code != CodeCore {
		t.Fatalf("error %v, want core", err)
	}
}

func idle(c *wasmCore) int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return len(c.idle)
}

func TestWhatIsNotTheCoreIsAnError(t *testing.T) {
	for label, wasm := range map[string][]byte{
		"garbage":        []byte("this is not WebAssembly"),
		"no exports":     {0, 'a', 's', 'm', 1, 0, 0, 0},
		"wrong exports":  counting(0),
		"reply of zeros": replying([]byte{0}, []byte{8}, ""),
		"not an object":  replying([]byte{0}, []byte{3}, "[1]"),
		"empty reply":    replying([]byte{0}, []byte{0}, ""),
		"outside":        replying([]byte{0x80, 0x80, 0x10}, []byte{8}, ""),
		"too long":       replying([]byte{0}, []byte{0x80, 0x80, 0x10}, ""),
	} {
		t.Run(label, func(t *testing.T) {
			c := newWasmCore(wasm)
			defer c.close()
			// Again, to see that a failure leaves nothing that blocks the next call.
			for range 2 * maxInstances {
				answer, err := c.call(background, []byte("{}"), callLimit)
				wantCore(t, err)
				if answer != nil || idle(c) != 0 {
					t.Fatalf("answer %q, %d idle", answer, idle(c))
				}
			}
		})
	}
}

// A trap is an error and the instance that trapped is not used again.
func TestATrapThrowsTheInstanceAway(t *testing.T) {
	c := newWasmCore(counting(2))
	defer c.close()
	ask := func(want string) {
		t.Helper()
		answer, err := c.call(background, []byte("{}"), callLimit)
		if err != nil || string(answer) != `{"ok":true,"n":`+want+`}` {
			t.Fatalf("answer %s, %v; want n %s", answer, err, want)
		}
	}
	ask("1")
	ask("2")
	_, err := c.call(background, []byte("x"), callLimit)
	wantCore(t, err)
	if idle(c) != 0 {
		t.Fatal("kept")
	}
	ask("1")
}

func TestTheReplyIsACopy(t *testing.T) {
	c := newWasmCore(counting(2))
	defer c.close()
	first, err := c.call(background, []byte("{}"), callLimit)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := c.call(background, []byte("{}"), callLimit); err != nil {
		t.Fatal(err)
	}
	if string(first) != `{"ok":true,"n":1}` {
		t.Fatalf("first %s", first)
	}
}

func TestWaitingForAnInstanceStops(t *testing.T) {
	c := newWasmCore(counting(2))
	if want := min(maxInstances, runtime.GOMAXPROCS(0)); cap(c.slots) != want {
		t.Fatalf("%d slots, want %d", cap(c.slots), want)
	}
	for range cap(c.slots) {
		c.slots <- struct{}{}
	}
	ctx, cancel := context.WithTimeout(background, 10*time.Millisecond)
	defer cancel()
	_, err := c.call(ctx, []byte("{}"), callLimit)
	if CodeOf(err) != CodeTimeout || !errors.Is(err, context.DeadlineExceeded) {
		t.Fatal(err)
	}
	// Close wakes who waits.
	waiting := make(chan error, 1)
	go func() {
		_, err := c.call(background, []byte("{}"), callLimit)
		waiting <- err
	}()
	if err := c.close(); err != nil {
		t.Fatal(err)
	}
	wantCore(t, <-waiting)
}

func TestAContextThatIsDoneStopsOnlyTheWaiting(t *testing.T) {
	c := newWasmCore(counting(2))
	defer c.close()
	ctx, cancel := context.WithCancel(background)
	cancel()
	// The stand-in counts its calls with one digit.
	for range 9 {
		if _, err := c.call(ctx, []byte("{}"), callLimit); err != nil {
			t.Fatal(err)
		}
	}
}

func TestAfterCloseEveryCallFails(t *testing.T) {
	c := newWasmCore(counting(2))
	if _, err := c.call(background, []byte("{}"), callLimit); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if err := c.close(); err != nil {
			t.Fatal(err)
		}
	}
	_, err := c.call(background, []byte("{}"), callLimit)
	wantCore(t, err)
}

// A compile that failed is tried again, so bytes that are right then work.
func TestAFailedCompileIsTriedAgain(t *testing.T) {
	c := newWasmCore([]byte("garbage"))
	defer c.close()
	_, err := c.call(background, []byte("{}"), callLimit)
	wantCore(t, err)
	c.mu.Lock()
	c.wasm = counting(2)
	c.mu.Unlock()
	if _, err := c.call(background, []byte("{}"), callLimit); err != nil {
		t.Fatal(err)
	}
}

func TestTheDefaultLimits(t *testing.T) {
	got, err := Limits{}.withDefaults()
	want := Limits{Notes: 200, Text: 400, Block: 6000, Learn: 20 * time.Second, Recall: 300 * time.Millisecond}
	if err != nil || got != want {
		t.Fatalf("limits %+v, %v", got, err)
	}
	given := Limits{Notes: 1, Text: 2, Block: 3, Learn: 4, Recall: 5}
	if got, err := given.withDefaults(); err != nil || got != given {
		t.Fatalf("limits %+v, %v", got, err)
	}
}
