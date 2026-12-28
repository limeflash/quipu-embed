// @ts-check
import { MemoryError } from './errors.js';

/**
 * @typedef {import('./index.js').State} State
 * @typedef {import('./index.js').Store} Store
 * @typedef {import('./protocol.js').Records} Records
 * @typedef {import('./protocol.js').Work} Work
 */

const ATTEMPTS = 3;

// The life of a record: docs/DESIGN.md, "Forget". Records of the core and of earlier wrappers begin
// at 1, far below the first; the last leaves room for all that `clear`, `drop` and `switch` add.
const FIRST_LIFE = 2 ** 32;
const LAST_LIFE = 2 ** 52;
const LIFE_SPAN = 2 ** 20;

function stale() {
  return new MemoryError('stale', 'something was erased after the call began');
}

/** Only has to differ from the others; it is no secret. */
function newLife() {
  return FIRST_LIFE + Math.floor(Math.random() * (LAST_LIFE - FIRST_LIFE));
}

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
  /**
   * How often each person was forgotten here: a call from before that must write nothing.
   *
   * @type {Map<string, number>}
   */
  const forgets = new Map();

  /** @type {Records['start']} */
  function start(user, { exact = false } = {}) {
    const before = forgets.get(user) ?? 0;
    /** @type {import('./protocol.js').Work} */
    const work = {
      user,
      exact,
      epoch: null,
      ended: false,
      forgotten: () => work.ended || (forgets.get(user) ?? 0) !== before,
    };
    return work;
  }

  /**
   * @param {Work} work
   * @returns {never}
   */
  function end(work) {
    work.ended = true;
    throw stale();
  }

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
   * The record, if it is still the one the work began with.
   *
   * @type {Records['find']}
   */
  async function find(work) {
    const record = await load(work.user);
    if (work.forgotten()) {
      end(work);
    }
    if (!record) {
      return work.epoch === null ? null : end(work);
    }
    const { epoch } = record.state;
    // Of a damaged record the core says what is wrong.
    if (Number.isSafeInteger(epoch)) {
      work.epoch ??= epoch;
      const grown = epoch - work.epoch;
      if (grown < 0 || grown > LIFE_SPAN) {
        end(work);
      }
      if (work.exact && grown > 0) {
        // The person is still there, so what the work did still counts.
        throw stale();
      }
    }
    return record;
  }

  /**
   * Begins the record of a person who has none, with nothing in it. This is the only save without
   * a revision, so a `forget` that comes before it cannot be followed by a note.
   *
   * @type {Records['create']}
   */
  async function create(work, signal) {
    const { state } = await invoke('prune', null);
    state.epoch = newLife();
    if (signal?.aborted) {
      throw new MemoryError('aborted');
    }
    if (work.forgotten()) {
      end(work);
    }
    if (await save(work.user, { state, purgeAt: null }, null)) {
      work.epoch = state.epoch;
      return state;
    }
    // Someone else has begun it: go on with theirs. When it is gone again, the person was forgotten
    // meanwhile, or the store refuses what it should take. Beginning another could bring a note back.
    const record = await find(work);
    if (!record) {
      throw new MemoryError('conflict');
    }
    return record.state;
  }

  /**
   * Read, change, write; when someone else wrote first, all of it again.
   *
   * @type {Records['update']}
   */
  async function update(work, step, { signal, begins = false } = {}) {
    for (let attempt = 0; attempt < ATTEMPTS; attempt += 1) {
      let record = await find(work);
      if (!record && begins) {
        await create(work, signal);
        record = await find(work);
      }
      const { value, write } = await step(record);
      if (signal?.aborted) {
        throw new MemoryError('aborted');
      }
      if (!write) {
        return value;
      }
      if (work.forgotten()) {
        end(work);
      }
      if (!record) {
        // A change of nothing that is there: no core gives one.
        throw new MemoryError('core');
      }
      if (await save(work.user, write, record.rev)) {
        return value;
      }
    }
    throw new MemoryError('conflict');
  }

  /**
   * Counted before the store erases: work that has not seen the count saves over a revision that is
   * erased after it.
   *
   * @type {Records['forget']}
   */
  async function forget(user) {
    forgets.set(user, (forgets.get(user) ?? 0) + 1);
    try {
      await store.forget(user);
    } catch {
      throw new MemoryError('store');
    }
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
   * corrects the `purgeAt` kept beside it. Gives false when there is no record, or no longer.
   *
   * @type {Records['clean']}
   */
  async function clean(work, always) {
    try {
      return await update(work, async record => {
        if (!record) {
          return { value: false };
        }
        const reply = await invoke('prune', record.state);
        return { value: true, write: always || reply.changed ? reply : undefined };
      });
    } catch (error) {
      if (work.ended) {
        return false;
      }
      throw error;
    }
  }

  return { start, load, find, create, read, update, clean, forget };
}
