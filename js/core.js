// @ts-check
import { MemoryError, coreCode } from './errors.js';

/**
 * @typedef {import('./index.js').Wasm} Wasm
 * @typedef {import('./protocol.js').Core} Core
 * @typedef {import('./protocol.js').Invoke} Invoke
 * @typedef {import('./protocol.js').Operation} Operation
 * @typedef {object} Exports
 * @property {WebAssembly.Memory} memory
 * @property {(length: number) => number} qe_alloc
 * @property {(pointer: number, length: number) => number} qe_call
 * @property {() => number} qe_out
 */

/**
 * @param {Wasm | Promise<Wasm>} wasm
 * @returns {Promise<Exports>}
 */
async function instantiate(wasm) {
  const source = await wasm;
  // Workers allow only a ready module: compiling bytes there counts as dynamic code.
  const module = source instanceof WebAssembly.Module ? source : await WebAssembly.compile(source);
  const instance = await WebAssembly.instantiate(module, {});
  return /** @type {Exports} */ (/** @type {unknown} */ (instance.exports));
}

/**
 * No `await` in here: the buffers belong to the latest call, and the memory may move during it.
 *
 * @param {Exports} core
 * @param {object} request
 * @returns {object}
 */
function exchange(core, request) {
  const input = new TextEncoder().encode(JSON.stringify(request));
  const pointer = core.qe_alloc(input.length);
  new Uint8Array(core.memory.buffer, pointer, input.length).set(input);
  const length = core.qe_call(pointer, input.length);
  const output = new Uint8Array(core.memory.buffer, core.qe_out(), length);
  return JSON.parse(new TextDecoder().decode(output));
}

/**
 * The WebAssembly core, loaded on the first call.
 *
 * @param {Wasm | Promise<Wasm>} wasm
 * @returns {Core}
 */
export function createCore(wasm) {
  // A promise that rejects before the first call must not end up unhandled.
  Promise.resolve(wasm).catch(() => {});
  /** @type {Promise<Exports> | undefined} */
  let loading;

  function load() {
    loading ??= instantiate(wasm).catch(error => {
      loading = undefined;
      throw error;
    });
    return loading;
  }

  return {
    async call(request) {
      const core = await load();
      try {
        return exchange(core, request);
      } catch (error) {
        // After a trap the instance cannot be trusted; the next call makes a new one.
        loading = undefined;
        throw error;
      }
    },
  };
}

/**
 * Calls of the core with the common input filled in and failures turned into `MemoryError`.
 *
 * @param {Core} core
 * @param {() => number} now
 * @param {import('./index.js').Limits} limits
 * @returns {Invoke}
 */
export function createInvoke(core, now, limits) {
  const common = { notes: limits.notes, text: limits.text, block: limits.block };

  /**
   * @template {Operation} K
   * @param {K} operation
   * @param {import('./index.js').State | null} state
   * @param {Record<string, unknown>} [args]
   * @returns {Promise<import('./protocol.js').CoreReplies[K]>}
   */
  async function invoke(operation, state, args) {
    /** @type {{ ok?: unknown, error?: unknown }} */
    let reply;
    try {
      reply = await core.call({ ...args, do: operation, state, now: now(), limits: common });
    } catch {
      throw new MemoryError('core');
    }
    if (reply?.ok !== true) {
      throw new MemoryError(coreCode(reply?.error));
    }
    return /** @type {import('./protocol.js').CoreReplies[K]} */ (/** @type {unknown} */ (reply));
  }

  return invoke;
}
