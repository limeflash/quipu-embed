// A core that does not return. Each scenario with one runs in a process of its own: without the
// time limit the whole process freezes at the next garbage collection, and no test in it could
// fail.
package quipuembed

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"maps"
	"math/rand/v2"
	"os"
	"os/exec"
	"runtime"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/tetratelabs/wazero/sys"
)

const (
	hungLimit  = 300 * time.Millisecond
	childLimit = time.Minute
	childOf    = "QUIPU_EMBED_HUNG_TEST" // the test that a child process runs
)

// forever is a request that counting never returns from.
var forever = []byte("zzz")

// Alone runs scenario in a child process, once with the processors there are and once with one.
func Alone(t *testing.T, scenario func(t *testing.T)) {
	t.Helper()
	test := t.Name()
	if os.Getenv(childOf) == test {
		scenario(t)
		return
	}
	program, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	t.Parallel()
	for label, environment := range map[string][]string{
		"processors as they are": nil, "one processor": {"GOMAXPROCS=1"},
	} {
		t.Run(label, func(t *testing.T) {
			t.Parallel()
			ctx, cancel := context.WithTimeout(background, childLimit)
			defer cancel()
			child := exec.CommandContext(ctx, program,
				"-test.run=^"+test+"$", "-test.v", "-test.count=1")
			child.Env = append(append(os.Environ(), childOf+"="+test), environment...)
			child.WaitDelay = time.Second
			out, err := child.CombinedOutput()
			// A child that ran no test ends well too.
			if err != nil || !bytes.Contains(out, []byte("--- PASS: "+test+" ")) {
				t.Fatalf("the child: %v\n%s", err, out)
			}
		})
	}
}

// looping is a module whose start section never returns.
func looping() []byte {
	module := []byte{0, 'a', 's', 'm', 1, 0, 0, 0}
	for _, part := range [][]byte{
		section(1, vector([]byte{0x60, 0, 0})...),
		section(3, 1, 0),
		section(8, 0),
		section(10, vector(body(0x03, 0x40, 0x0c, 0, 0x0b))...), // loop, br 0, end
	} {
		module = append(module, part...)
	}
	return module
}

// filling is a module whose qe_out spends some microseconds in one instruction, with no loop
// header at which wazero would look at the deadline. It is the last function of a call, so the call
// can return well after its time ran out, with its module being closed.
func filling() []byte {
	module := []byte{0, 'a', 's', 'm', 1, 0, 0, 0}
	const i32 = 0x7f
	for _, part := range [][]byte{
		section(1, vector(
			[]byte{0x60, 1, i32, 1, i32}, []byte{0x60, 2, i32, i32, 1, i32}, []byte{0x60, 0, 1, i32},
		)...),
		section(3, 3, 0, 1, 2),
		section(5, 1, 0, 4), // four pages of 64 KiB
		section(7, vector(
			name("memory", 2, 0), name("qe_alloc", 0, 0), name("qe_call", 0, 1), name("qe_out", 0, 2),
		)...),
		section(10, vector(
			body(0x41, 0x80, 0x08),
			body(0x41, byte(len(template))),
			body(
				0x41, 0x80, 0x80, 0x04, // from the second page,
				0x41, 0, // zeros
				0x41, 0x80, 0x80, 0x0c, // over three pages:
				0xfc, 0x0b, 0, // memory.fill
				0x41, 0,
			),
		)...),
		section(11, append([]byte{1, 0, 0x41, 0, 0x0b, byte(len(template))}, template...)...),
	} {
		module = append(module, part...)
	}
	return module
}

// hungError checks the error of a call that ran out of time. It may run on any goroutine.
func hungError(t *testing.T, answer []byte, err error) {
	t.Helper()
	var ours *Error
	var exit *sys.ExitError
	if answer != nil || !errors.As(err, &ours) || ours.Code != CodeCore ||
		!strings.Contains(err.Error(), "did not answer in time") ||
		errors.Is(err, context.DeadlineExceeded) || errors.Is(err, context.Canceled) ||
		errors.As(err, &exit) {
		t.Errorf("answer %q, error %v; want core, not answered in time", answer, err)
	}
}

// hungCalls makes this many calls at once that run into limit.
func hungCalls(
	t *testing.T, c *wasmCore, calls int, request []byte, limit time.Duration,
) {
	t.Helper()
	var running sync.WaitGroup
	for range calls {
		running.Go(func() {
			answer, err := c.call(background, request, limit)
			hungError(t, answer, err)
		})
	}
	running.Wait()
}

// answers makes a call that must succeed, with the time the app's calls have.
func answers(t *testing.T, c *wasmCore, want string) {
	t.Helper()
	answer, err := c.call(background, []byte("{}"), callLimit)
	if err != nil || string(answer) != `{"ok":true,"n":`+want+`}` {
		t.Fatalf("answer %s, %v; want n %s", answer, err, want)
	}
}

// sound checks that no call holds a slot and that no closed instance is kept.
func sound(t *testing.T, c *wasmCore) {
	t.Helper()
	if held := len(c.slots); held != 0 {
		t.Fatalf("%d slots are held", held)
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	for _, kept := range c.idle {
		if kept.module.IsClosed() {
			t.Fatal("a closed instance is kept")
		}
	}
}

func TestAHungCallIsCoreAndTheNextWorks(t *testing.T) {
	Alone(t, func(t *testing.T) {
		c := newWasmCore(counting(2))
		defer c.close()
		answers(t, c, "1")
		answers(t, c, "2")
		hungCalls(t, c, 1, forever, hungLimit)
		sound(t, c)
		// The count starts again: the instance is a new one.
		answers(t, c, "1")

		// A context of the caller that is done neither ends the call nor gives it its error.
		cancelled, cancel := context.WithCancel(background)
		cancel()
		answer, err := c.call(cancelled, forever, hungLimit)
		hungError(t, answer, err)
	})
}

func TestAHungCallHoldsNoTimerAndNoGarbageCollection(t *testing.T) {
	Alone(t, func(t *testing.T) {
		c := newWasmCore(counting(2))
		defer c.close()
		answers(t, c, "1")
		ended := make(chan struct{})
		go func() {
			defer close(ended)
			hungCalls(t, c, 1, forever, 2*time.Second)
		}()
		for len(c.slots) == 0 {
			time.Sleep(time.Millisecond)
		}
		time.Sleep(hungLimit / 3) // by now the loop runs
		runtime.GC()
		<-time.After(10 * time.Millisecond)
		select {
		case <-ended:
			t.Error("they were held until the call ended")
		default:
		}
		<-ended
	})
}

func TestHungCallsGiveTheirSlotsBack(t *testing.T) {
	Alone(t, func(t *testing.T) {
		c := newWasmCore(counting(2))
		defer c.close()
		answers(t, c, "1")
		for range 3 {
			hungCalls(t, c, 1, forever, hungLimit)
			sound(t, c)
		}
		for range 3 {
			hungCalls(t, c, cap(c.slots), forever, hungLimit)
			sound(t, c)
		}
		// Every slot can be taken at once, and calls work.
		for range cap(c.slots) {
			select {
			case c.slots <- struct{}{}:
			default:
				t.Fatal("a slot was lost")
			}
		}
		for range cap(c.slots) {
			<-c.slots
		}
		var running sync.WaitGroup
		for range cap(c.slots) {
			running.Go(func() {
				if _, err := c.call(background, []byte("{}"), callLimit); err != nil {
					t.Error(err)
				}
			})
		}
		running.Wait()
		sound(t, c)
	})
}

func TestAHungStartSectionIsCore(t *testing.T) {
	Alone(t, func(t *testing.T) {
		c := newWasmCore(looping())
		defer c.close()
		// One more than there are slots: the last one gets a slot that came back.
		hungCalls(t, c, cap(c.slots)+1, []byte("{}"), hungLimit)
		sound(t, c)
		if idle(c) != 0 {
			t.Fatal("kept")
		}
	})
}

// The calls that run have a long time yet: Close stops them.
func TestCloseStopsWhatDoesNotEnd(t *testing.T) {
	Alone(t, func(t *testing.T) {
		c := newWasmCore(counting(2))
		answers(t, c, "1")
		c.grace = hungLimit
		var running sync.WaitGroup
		for range cap(c.slots) {
			running.Go(func() {
				_, err := c.call(background, forever, childLimit)
				if CodeOf(err) != CodeCore || !strings.Contains(err.Error(), "closed") {
					t.Errorf("a call that ran: %v", err)
				}
			})
		}
		for len(c.slots) < cap(c.slots) {
			time.Sleep(time.Millisecond)
		}
		for range 2 * maxInstances {
			running.Go(func() {
				_, err := c.call(background, forever, childLimit)
				if CodeOf(err) != CodeCore || !strings.Contains(err.Error(), "closed") {
					t.Errorf("a call that waited: %v", err)
				}
			})
		}
		time.Sleep(hungLimit / 3) // by now they wait
		began := time.Now()
		if err := c.close(); err != nil {
			t.Error(err)
		}
		if took := time.Since(began); took < c.grace || took > c.grace+5*time.Second {
			t.Errorf("close took %v", took)
		}
		running.Wait()
	})
}

// onDone does something when it is asked for its channel, which a select does before it chooses.
type onDone struct {
	context.Context
	do func()
}

func (c onDone) Done() <-chan struct{} {
	c.do()
	return nil
}

func TestASlotThatComesWithCloseIsGivenBack(t *testing.T) {
	// select picks at random among what is ready, so once would prove little.
	for range 100 {
		c := newWasmCore(nil)
		for range cap(c.slots) {
			c.slots <- struct{}{}
		}
		// Between the first try for a slot and the waiting, a slot comes back and Close begins.
		err := c.wait(onDone{background, func() {
			<-c.slots
			close(c.closing)
		}})
		wantCore(t, err)
		if len(c.slots) != cap(c.slots)-1 {
			t.Fatal("the slot was kept")
		}
	}
}

func TestAtTheDeadlineNoClosedInstanceIsKept(t *testing.T) {
	c := newWasmCore(filling())
	defer c.close()
	ask := func(limit time.Duration) ([]byte, error) {
		return c.call(background, []byte("{}"), limit)
	}
	if _, err := ask(callLimit); err != nil {
		t.Fatal(err)
	}
	// A machine may be slow: limits around the time that a call takes here.
	window := 100 * time.Microsecond
	for {
		_, err := ask(window)
		if err == nil {
			break
		}
		if window *= 2; window > callLimit {
			t.Fatal(err)
		}
	}
	var answered, late int
	var mu sync.Mutex
	for range 5000 {
		limit := rand.N(3 * window)
		var running sync.WaitGroup
		for range 4 {
			running.Go(func() {
				answer, err := ask(limit)
				mu.Lock()
				defer mu.Unlock()
				if err != nil {
					late++
					hungError(t, answer, err)
					return
				}
				answered++
				if string(answer) != template {
					t.Errorf("answer %s", answer)
				}
			})
		}
		running.Wait()
		sound(t, c)
	}
	// A watcher that was still to close something has done it by now.
	time.Sleep(50 * time.Millisecond)
	sound(t, c)
	for range 2 * maxInstances {
		if answer, err := ask(callLimit); err != nil || string(answer) != template {
			t.Fatalf("answer %s, %v", answer, err)
		}
	}
	if answered == 0 || late == 0 {
		t.Fatalf("%d answered, %d out of time: the deadline was never near", answered, late)
	}
}

// noting refuses every call and notes the limit it was given.
type noting map[string]time.Duration

func (n noting) call(_ context.Context, request []byte, limit time.Duration) ([]byte, error) {
	var asked struct{ Do string }
	if err := json.Unmarshal(request, &asked); err != nil {
		return nil, err
	}
	n[asked.Do] = max(n[asked.Do], limit)
	return []byte(`{"ok":false,"error":"input"}`), nil
}

func (noting) close() error { return nil }

// readOnlyStore has a record and is not asked for anything else.
type readOnlyStore struct{ Store }

func (readOnlyStore) Load(context.Context, string) (*Record, error) {
	return &Record{Data: `{"v":1,"epoch":1}`, Rev: 1}, nil
}

func TestOnlyAnImportGetsMoreTime(t *testing.T) {
	given := noting{}
	model := func(context.Context, ModelRequest) (ModelReply, error) { return ModelReply{}, nil }
	memory, err := newMemory(Options{Store: readOnlyStore{}, Model: model}, given)
	if err != nil {
		t.Fatal(err)
	}
	user, err := memory.ForUser("reader")
	if err != nil {
		t.Fatal(err)
	}
	_, _ = user.Notes.Import(background, []ImportNote{{Text: "Пьёт чай"}}, ImportOptions{})
	_, _ = user.Notes.Remove(background, 1)
	want := noting{"version": callLimit, "import": importLimit, "remove": callLimit}
	if !maps.Equal(given, want) {
		t.Fatalf("limits %v, want %v", given, want)
	}
}
