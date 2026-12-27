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

	"github.com/tetratelabs/wazero"
	"github.com/tetratelabs/wazero/api"
)

const (
	memoryPages  = 1024 // of 64 KiB: an instance has at most 64 MiB
	maxInstances = 4
)

// core is what the wrapper needs of the core: one JSON request in, one JSON reply out.
type core interface {
	call(ctx context.Context, request []byte) ([]byte, error)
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
	return &wasmCore{
		// The app may use its buffer again.
		wasm:    bytes.Clone(wasm),
		slots:   make(chan struct{}, min(maxInstances, runtime.GOMAXPROCS(0))),
		closing: make(chan struct{}),
	}
}

func errClosed() error {
	return &Error{Code: CodeCore, Err: errors.New("the memory is closed")}
}

func (c *wasmCore) call(ctx context.Context, request []byte) (answer []byte, err error) {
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
	used, err = c.acquire()
	if err == nil {
		answer, err = used.exchange(request)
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
		return nil
	case <-c.closing:
		return errClosed()
	case <-ctx.Done():
		return stopped(ctx.Err())
	}
}

// acquire takes an idle instance or makes one, compiling the module first if need be. A compile
// that failed is tried again by the next call.
func (c *wasmCore) acquire() (*instance, error) {
	compiledRuntime, compiled, idle, err := c.prepare()
	if err != nil || idle != nil {
		return idle, err
	}
	// The wazero context is not that of the caller: a call that began is not interrupted.
	module, err := compiledRuntime.InstantiateModule(context.Background(), compiled,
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

func (c *wasmCore) prepare() (wazero.Runtime, wazero.CompiledModule, *instance, error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.compiled == nil {
		if c.runtime == nil {
			// Without WithCloseOnContextDone, which makes every call several times slower.
			c.runtime = wazero.NewRuntimeWithConfig(context.Background(),
				wazero.NewRuntimeConfig().WithMemoryLimitPages(memoryPages))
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
func (i *instance) exchange(request []byte) ([]byte, error) {
	ctx := context.Background()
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

// close waits for the calls that run and frees everything.
func (c *wasmCore) close() error {
	c.once.Do(func() {
		c.mu.Lock()
		c.done = true
		c.mu.Unlock()
		close(c.closing)
		c.running.Wait()

		c.mu.Lock()
		defer c.mu.Unlock()
		if c.runtime != nil {
			c.closed = c.runtime.Close(context.Background())
		}
		c.runtime, c.compiled, c.idle, c.wasm = nil, nil, nil, nil
	})
	return c.closed
}
