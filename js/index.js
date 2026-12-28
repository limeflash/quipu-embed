// @ts-check
import { learn, recall } from './answering.js';
import { createCore, createInvoke } from './core.js';
import { createCounters } from './counters.js';
import { createEdits } from './edits.js';
import { MemoryError, badInput } from './errors.js';
import { createRecords } from './records.js';
import {
  createDayOf, describeNotes, previousPeriod, ratesOf, readPeriod, summarize,
} from './stats.js';

/**
 * @typedef {import('./index.js').Options} Options
 * @typedef {import('./index.js').Memory} Memory
 * @typedef {import('./index.js').UserMemory} UserMemory
 * @typedef {import('./index.js').Limits} Limits
 * @typedef {import('./index.js').StatsOptions} StatsOptions
 * @typedef {import('./index.js').OwnerStats} OwnerStats
 * @typedef {import('./protocol.js').Context} Context
 */

export { MemoryError };

const PURGE_LIMIT = 100;

/** @type {Limits} */
const DEFAULT_LIMITS = { notes: 200, text: 400, block: 6000, learnMs: 20_000, recallMs: 300 };

/**
 * @param {Partial<Limits>} given
 * @returns {Limits}
 */
function withDefaults(given) {
  const limits = { ...DEFAULT_LIMITS };
  for (const name of /** @type {(keyof Limits)[]} */ (Object.keys(limits))) {
    limits[name] = given[name] ?? limits[name];
  }
  return limits;
}

/**
 * @param {Options & { core?: import('./protocol.js').Core }} options `core` replaces the
 *   WebAssembly in tests of the wrapper
 * @returns {Context}
 */
function createContext(options) {
  const {
    wasm, store, model, rules = {}, limits: given = {}, timeZone = 'UTC', now = Date.now, waitUntil,
  } = options;
  const dayOf = createDayOf(timeZone);
  const core = options.core ?? (wasm && createCore(wasm));
  if (!store || !model || !core) {
    throw badInput('createMemory needs store, model and wasm');
  }
  const limits = withDefaults(given);
  const invoke = createInvoke(core, now, limits);
  return {
    store,
    model,
    now,
    limits,
    rulesFor: user => (typeof rules === 'function' ? rules(user) : rules),
    invoke,
    records: createRecords(store, invoke),
    counters: createCounters({ store, dayOf, now, waitUntil }),
  };
}

/**
 * The counters of a period and of the one before it.
 *
 * @param {Context} context
 * @param {string | undefined} user nothing for all people
 * @param {StatsOptions} options
 */
async function counted(context, user, options) {
  const period = readPeriod(options);
  const spans = [period, previousPeriod(period)];
  const who = user === undefined ? {} : { user };
  let rows;
  let earlier;
  try {
    [rows, earlier] = await Promise.all(
      spans.map(({ from, to }) => context.store.counts({ ...who, from, to })),
    );
  } catch {
    throw new MemoryError('store');
  }
  return summarize(rows, earlier, period, user === undefined);
}

/**
 * @param {Context} context
 * @param {string} user
 * @returns {UserMemory}
 */
function userMemory(context, user) {
  return {
    ...createEdits(context, user),
    recall: options => recall(context, user, options),
    learn: options => learn(context, user, options),
    async stats(options) {
      const summary = await counted(context, user, options);
      const notes = (await context.records.read(user))?.notes ?? [];
      return { ...summary, ...describeNotes(notes) };
    },
  };
}

/**
 * Cleans the records that are due, one after another.
 *
 * @param {Context} context
 * @param {{ limit?: number }} [options]
 */
async function purge(context, { limit = PURGE_LIMIT } = {}) {
  if (!Number.isSafeInteger(limit) || limit < 1) {
    throw badInput('limit must be a positive integer');
  }
  // A core that does not fit is one error, not a failure of every record.
  await context.invoke.version();
  let due;
  try {
    // One more than asked for, to tell whether anything is left.
    due = await context.store.due(context.now(), limit + 1);
  } catch {
    throw new MemoryError('store');
  }
  let cleaned = 0;
  let failed = 0;
  for (const user of due.slice(0, limit)) {
    try {
      const { records } = context;
      cleaned += await records.clean(records.start(user), true) ? 1 : 0;
    } catch {
      failed += 1;
    }
  }
  return { cleaned, failed, more: due.length > limit };
}

/**
 * @param {Options & { core?: import('./protocol.js').Core }} options
 * @returns {Memory}
 */
export function createMemory(options) {
  const context = createContext(options);
  return {
    forUser(userId) {
      if (typeof userId !== 'string' || userId.trim() === '') {
        throw badInput('the user id is empty');
      }
      return userMemory(context, userId);
    },

    async asks(message) {
      if (typeof message !== 'string') {
        throw badInput('message must be a string');
      }
      try {
        return (await context.invoke('asks', null, { message })).asked;
      } catch {
        // The learn that follows reports what is wrong with the core.
        return null;
      }
    },

    version: () => context.invoke.version(),

    purge: options => purge(context, options),

    admin: {
      async stats(options) {
        const summary = await counted(context, undefined, options);
        const rates = ratesOf(summary.totals);
        return /** @type {OwnerStats} */ ({ ...summary, rates });
      },
    },
  };
}
