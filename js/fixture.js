// What the tests of the wrapper share.
import { readFile } from 'node:fs/promises';
import { fakeCore } from './fake-core.js';
import { createMemory } from './index.js';
import { memoryStore, scriptedModel } from './testing.js';

export const START = Date.parse('2026-05-10T12:00:00Z');
export const DAY = 86_400_000;

/** An answer of the model that adds these notes. */
export const adds = (...texts) => JSON.stringify({ changes: texts.map(text => ({ do: 'add', text })) });

/**
 * A memory over a store in memory and the stand-in core. `script` is what the model answers;
 * the rest goes to `createMemory`.
 */
export function fixture({ script, ...options } = {}) {
  const clock = { time: START };
  const store = options.store ?? memoryStore();
  const model = options.model ?? scriptedModel(script);
  const memory = createMemory({ core: fakeCore(), now: () => clock.time, ...options, store, model });
  return { memory, store, model, clock, user: memory.forUser('reader') };
}

const built = new URL('../target/wasm32-unknown-unknown/release/quipu_embed.wasm', import.meta.url);

/** The real core, or undefined when it is not built. `QUIPU_EMBED_WASM` names another one. */
export async function realCore() {
  const given = process.env.QUIPU_EMBED_WASM;
  try {
    return await readFile(given ?? built);
  } catch (error) {
    if (given || error.code !== 'ENOENT') {
      throw error;
    }
    return undefined;
  }
}

/** The saved record, or null. */
export async function saved(store, user = 'reader') {
  const record = await store.load(user);
  return record && JSON.parse(record.data);
}

/** Counters of a person, all days added together. */
export async function counters(store, user = 'reader') {
  const totals = {};
  for (const row of await store.counts({ user, from: '0000-01-01', to: '9999-12-31' })) {
    for (const [name, value] of Object.entries(row)) {
      if (typeof value === 'number') {
        totals[name] = (totals[name] ?? 0) + value;
      }
    }
  }
  return totals;
}

/** A promise and the function that fulfils it, to hold a model or a store. */
export function gate() {
  let open;
  const promise = new Promise(resolve => {
    open = resolve;
  });
  return { promise, open };
}
