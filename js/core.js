// @ts-check
import { MemoryError, coreCode } from './errors.js';

/**
 * @typedef {import('./index.js').Wasm} Wasm
 * @typedef {import('./index.js').CoreVersion} CoreVersion
 * @typedef {import('./protocol.js').Core} Core
 * @typedef {import('./protocol.js').Invoke} Invoke
 * @typedef {import('./protocol.js').Operation} Operation
 * @typedef {object} Exports
 * @property {WebAssembly.Memory} memory
 * @property {(length: number) => number} qe_alloc
 * @property {(pointer: number, length: number) => number} qe_call
 * @property {() => number} qe_out
 */

// The contracts this wrapper works with: docs/DESIGN.md, "The promise". 0 is a core from before 0.2.0.
const OLDEST_CONTRACT = 0;
const NEWEST_CONTRACT = 1;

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

/** @param {unknown} value */
function isPositive(value) {
  return Number.isSafeInteger(value) && Number(value) > 0;
}

/**
 * What the core is. One that this wrapper cannot work with is the error `contract`.
 *
 * @param {Core} core
 * @returns {Promise<CoreVersion>}
 */
async function askVersion(core) {
  /** @type {any} */
  let reply;
  try {
    reply = await core.call({ do: 'version' });
  } catch {
    throw new MemoryError('core');
  }
  // A core from before 0.2.0 does not know the call.
  if (reply?.ok === false && reply.error === 'input') {
    return { version: null, contract: 0, reads: [1], writes: 1 };
  }
  if (reply?.ok !== true || !isPositive(reply.contract)) {
    throw new MemoryError('core');
  }
  const { version, contract, reads, writes } = reply;
  // First of all: with another contract the rest of the reply may be anything.
  if (contract > NEWEST_CONTRACT) {
    const name = /^[\d.]+$/.test(version) ? `the core ${version}` : 'the core';
    const range = `${OLDEST_CONTRACT} to ${NEWEST_CONTRACT}`;
    throw new MemoryError('contract', `${name} has contract ${contract}, this wrapper takes ${range}`);
  }
  const isWhole = typeof version === 'string' && version !== '' && isPositive(writes)
    && Array.isArray(reads) && reads.length > 0 && reads.every(isPositive);
  if (!isWhole) {
    throw new MemoryError('core');
  }
  return { version, contract, reads, writes };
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
  /** @type {Promise<CoreVersion> | undefined} */
  let known;

  /** Asked once; after a failure, again. */
  async function version() {
    known ??= askVersion(core).catch(error => {
      known = undefined;
      throw error;
    });
    const found = await known;
    return { ...found, reads: [...found.reads] };
  }

  const common = { notes: limits.notes, text: limits.text, block: limits.block };

  /**
   * @template {Operation} K
   * @param {K} operation
   * @param {import('./index.js').State | null} state
   * @param {Record<string, unknown>} [args]
   * @returns {Promise<import('./protocol.js').CoreReplies[K]>}
   */
  async function invoke(operation, state, args) {
    // Before a note is given, changed or sent to the model: does this core fit?
    await version();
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

  /**
   * A core from before 0.3.0 does not know `import`. It answers `input` even to one that takes in
   * nothing, which a core that knows the call does not.
   */
  async function canImport() {
    /** @type {any} */
    let reply;
    try {
      reply = await core.call({ do: 'import', notes: [] });
    } catch {
      // A core that fails here has not said that it lacks the call.
      return true;
    }
    return !(reply?.ok === false && reply.error === 'input');
  }

  return Object.assign(invoke, { version, canImport });
}
