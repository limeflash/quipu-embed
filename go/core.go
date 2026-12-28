// The WebAssembly core: compiled once, run in a few instances. Its ABI is three functions.
package quipuembed

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"runtime"
	"slices"
	"sync"
	"time"

	"github.com/tetratelabs/wazero"
	"github.com/tetratelabs/wazero/api"
)

const (
	memoryPages  = 1024 // of 64 KiB: an instance has at most 64 MiB
	maxInstances = 4
	// callLimit is how long one call of the core may take before it is given up. It is far more than
	// a call needs, also on a slow server: it is there for a core that never returns.
	callLimit = 5 * time.Second
	// importLimit is that of an import, where every note is compared with all before it: 200 long
	// ones take seconds, more than a minute when the app allows a thousand notes or when wazero
	// has no compiler for the processor.
	importLimit = 5 * time.Minute
)

// core is what the wrapper needs of the core: one JSON request in, one JSON reply out, within limit.
type core interface {
	call(ctx context.Context, request []byte, limit time.Duration) ([]byte, error)
	close() error
}

// instance serves one call at a time.
type instance struct {
	module           api.Module
	alloc, call, out api.Function
}

type wasmCore struct {
	slots   chan struct{} // one for each call that runs
	closing chan struct{}
	running sync.WaitGroup
	alive   context.Context // of every call that runs; not that of a caller
	stop    context.CancelFunc
	grace   time.Duration // that close gives them: callLimit, but tests set it
	once    sync.Once
	closed  error // what closing the runtime gave

	mu       sync.Mutex // guards what follows
	done     bool
	wasm     []byte
	runtime  wazero.Runtime
	compiled wazero.CompiledModule
	idle     []*instance
}

func newWasmCore(wasm []byte) *wasmCore {
	alive, stop := context.WithCancel(context.Background())
	return &wasmCore{
		alive: alive,
		stop:  stop,
		grace: callLimit,
		// The app may use its buffer again.
		wasm:    bytes.Clone(wasm),
		slots:   make(chan struct{}, min(maxInstances, runtime.GOMAXPROCS(0))),
		closing: make(chan struct{}),
	}
}

func errClosed() error {
	return &Error{Code: CodeCore, Err: errors.New("the memory is closed")}
}

func (c *wasmCore) call(
	ctx context.Context, request []byte, limit time.Duration,
) (answer []byte, err error) {
	if !c.begin() {
		return nil, errClosed()
	}
	defer c.running.Done()
	if err := c.wait(ctx); err != nil {
		return nil, err
	}
	defer func() { <-c.slots }()

	var used *instance
	healthy := false
	// Deferred calls run last first: a panic is recovered before the instance is judged.
	defer func() { c.release(used, healthy) }()
	defer func() {
		if recovered := recover(); recovered != nil {
			answer, err = nil, &Error{Code: CodeCore, Err: panicked(recovered)}
		}
	}()
	host, compiled, used, err := c.prepare()
	if err != nil {
		return nil, &Error{Code: CodeCore, Err: err}
	}
	// One time limit for making the instance, which runs the start section of the module, and for
	// the exchange. Not the context of the caller: a call that began is not interrupted by it.
	timed, cancel := context.WithTimeout(c.alive, limit)
	defer cancel()
	if used == nil {
		used, err = instantiate(timed, host, compiled)
	}
	if err == nil {
		answer, err = used.exchange(timed, request)
	}
	// wazero closes the module when the context of a call ends, and may do so just after a call
	// that returned well: past the limit neither the answer nor the instance is kept. While Err is
	// nil, every call above has already told its watcher to stop, so none will close it later.
	// The error is not wazero's: errors.Is takes that for a deadline of the caller.
	if timed.Err() != nil {
		if c.alive.Err() != nil {
			return nil, errClosed()
		}
		err = errors.New("the core did not answer in time")
	}
	if err != nil {
		return nil, &Error{Code: CodeCore, Err: err}
	}
	healthy = true
	return answer, nil
}

func (c *wasmCore) begin() bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.done {
		return false
	}
	c.running.Add(1)
	return true
}

// wait takes a slot. The context stops the waiting, not a call that could start at once.
func (c *wasmCore) wait(ctx context.Context) error {
	select {
	case c.slots <- struct{}{}:
		return nil
	default:
	}
	select {
	case c.slots <- struct{}{}:
		// Had Close begun too, select picked one of the two at random. Close must not wait for
		// one more call.
		select {
		case <-c.closing:
			<-c.slots
			return errClosed()
		default:
			return nil
		}
	case <-c.closing:
		return errClosed()
	case <-ctx.Done():
		return stopped(ctx.Err())
	}
}

// instantiate makes an instance of the compiled module.
func instantiate(
	ctx context.Context, host wazero.Runtime, compiled wazero.CompiledModule,
) (*instance, error) {
	module, err := host.InstantiateModule(ctx, compiled,
		wazero.NewModuleConfig().WithName("").WithStartFunctions())
	if err != nil {
		return nil, fmt.Errorf("instantiate the core: %w", err)
	}
	made, err := exportsOf(module)
	if err != nil {
		_ = module.Close(context.Background())
		return nil, err
	}
	return made, nil
}

// prepare gives the runtime, the compiled module and an idle instance if there is one. It compiles
// the module first if need be; a compile that failed is tried again by the next call.
func (c *wasmCore) prepare() (wazero.Runtime, wazero.CompiledModule, *instance, error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.compiled == nil {
		if c.runtime == nil {
			// WithCloseOnContextDone makes every call several times slower. Without it a core that
			// loops stops the whole program: Go cannot interrupt machine code, and garbage
			// collection waits for it.
			c.runtime = wazero.NewRuntimeWithConfig(context.Background(),
				wazero.NewRuntimeConfig().WithMemoryLimitPages(memoryPages).
					WithCloseOnContextDone(true))
		}
		compiled, err := c.runtime.CompileModule(context.Background(), c.wasm)
		if err != nil {
			return nil, nil, nil, fmt.Errorf("compile the core: %w", err)
		}
		c.compiled = compiled
	}
	var idle *instance
	if last := len(c.idle) - 1; last >= 0 {
		idle, c.idle = c.idle[last], c.idle[:last]
	}
	return c.runtime, c.compiled, idle, nil
}

// release keeps a healthy instance and throws away one that cannot be trusted.
func (c *wasmCore) release(used *instance, healthy bool) {
	if used == nil {
		return
	}
	if !healthy {
		_ = used.module.Close(context.Background())
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.idle = append(c.idle, used)
}

func exportsOf(module api.Module) (*instance, error) {
	// Not Memory: without one that gives an interface which is not nil.
	if module.ExportedMemory("memory") == nil {
		return nil, errors.New("the core exports no memory")
	}
	i32 := api.ValueTypeI32
	var missing error
	export := func(name string, params int) api.Function {
		function := module.ExportedFunction(name)
		if function == nil ||
			!slices.Equal(function.Definition().ParamTypes(), slices.Repeat([]api.ValueType{i32}, params)) ||
			!slices.Equal(function.Definition().ResultTypes(), []api.ValueType{i32}) {
			missing = fmt.Errorf("the core does not export %s as it should", name)
		}
		return function
	}
	made := &instance{
		module: module,
		alloc:  export("qe_alloc", 1),
		call:   export("qe_call", 2),
		out:    export("qe_out", 0),
	}
	return made, missing
}

// exchange writes the request, calls the core and copies its reply out of the memory, which the
// next call writes over.
func (i *instance) exchange(ctx context.Context, request []byte) ([]byte, error) {
	memory := i.module.ExportedMemory("memory")
	result, err := i.alloc.Call(ctx, uint64(len(request)))
	if err != nil {
		return nil, err
	}
	input := api.DecodeU32(result[0])
	if !memory.Write(input, request) {
		return nil, errors.New("the buffer for the request is outside the memory")
	}
	result, err = i.call.Call(ctx, uint64(input), uint64(len(request)))
	if err != nil {
		return nil, err
	}
	size := api.DecodeU32(result[0])
	result, err = i.out.Call(ctx)
	if err != nil {
		return nil, err
	}
	view, inside := memory.Read(api.DecodeU32(result[0]), size)
	if !inside {
		return nil, errors.New("the reply is outside the memory")
	}
	if !json.Valid(view) || view[0] != '{' {
		return nil, errors.New("the reply is not a JSON object")
	}
	return bytes.Clone(view), nil
}

// close waits for the calls that run, for callLimit at most: then it stops them. A compiling of the
// core is waited for to its end. It frees everything.
func (c *wasmCore) close() error {
	c.once.Do(func() {
		c.mu.Lock()
		c.done = true
		c.mu.Unlock()
		close(c.closing)
		timer := time.AfterFunc(c.grace, c.stop)
		c.running.Wait()
		timer.Stop()
		c.stop()

		c.mu.Lock()
		defer c.mu.Unlock()
		if c.runtime != nil {
			c.closed = c.runtime.Close(context.Background())
		}
		c.runtime, c.compiled, c.idle, c.wasm = nil, nil, nil, nil
	})
	return c.closed
}
