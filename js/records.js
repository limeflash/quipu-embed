// @ts-check
import { MemoryError } from './errors.js';

/**
 * @typedef {import('./index.js').State} State
 * @typedef {import('./index.js').Store} Store
 * @typedef {import('./protocol.js').Records} Records
 */

const ATTEMPTS = 3;

/**
 * A record that says nothing is damaged, not an empty memory: the core would take `null` or `{}`
 * for a new person and the next save would write over it.
 *
 * @param {string} data
 * @returns {State}
 */
function parse(data) {
  let state;
  try {
    state = JSON.parse(data);
  } catch {
    throw new MemoryError('state');
  }
  const isObject = typeof state === 'object' && state !== null && !Array.isArray(state);
  if (!isObject || Object.keys(state).length === 0) {
    throw new MemoryError('state');
  }
  return state;
}

/**
 * @param {Store} store
 * @param {import('./protocol.js').Invoke} invoke
 * @returns {Records}
 */
export function createRecords(store, invoke) {
  /** @type {Records['load']} */
  async function load(user) {
    let record;
    try {
      record = await store.load(user);
    } catch {
      throw new MemoryError('store');
    }
    return record == null ? null : { rev: record.rev, state: parse(record.data) };
  }

  /**
   * @param {string} user
   * @param {{ state: State, purgeAt: number | null }} reply
   * @param {unknown} rev
   */
  async function save(user, reply, rev) {
    try {
      return await store.save(user, JSON.stringify(reply.state), rev, reply.purgeAt ?? null);
    } catch {
      throw new MemoryError('store');
    }
  }

  /**
   * Read, change, write; when someone else wrote first, all of it again.
   *
   * @type {Records['update']}
   */
  async function update(user, step, signal) {
    for (let attempt = 0; attempt < ATTEMPTS; attempt += 1) {
      const record = await load(user);
      const { value, write } = await step(record);
      if (signal?.aborted) {
        throw new MemoryError('aborted');
      }
      if (!write || await save(user, write, record?.rev ?? null)) {
        return value;
      }
    }
    throw new MemoryError('conflict');
  }

  /**
   * The record as the core reads it: checked, and without what is more than a day old.
   *
   * @type {Records['read']}
   */
  async function read(user) {
    const record = await load(user);
    return record && (await invoke('prune', record.state)).state;
  }

  /**
   * Saves the record without old log entries. `always` also saves an unchanged one, which
   * corrects the `purgeAt` kept beside it. Gives false when there is no record.
   *
   * @type {Records['clean']}
   */
  function clean(user, always) {
    return update(user, async record => {
      if (!record) {
        return { value: false };
      }
      const reply = await invoke('prune', record.state);
      return { value: true, write: always || reply.changed ? reply : undefined };
    });
  }

  return { load, read, update, clean };
}
