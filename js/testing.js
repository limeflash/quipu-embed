// @ts-check
// A store in memory and a scripted model: the real rules with no key and no network.

/** @typedef {import('./index.js').CounterRow} CounterRow */

const NOTHING_NEW = '{"said":[],"changes":[]}';

/** @returns {import('./index.js').Store} */
export function memoryStore() {
  /** @type {Map<string, { data: string, rev: number, purgeAt: number | null }>} */
  const records = new Map();
  /** @type {Map<string, CounterRow>} */
  const rows = new Map();
  // Never reused, so that a record made again is not taken for the old one.
  let revision = 0;

  return {
    async load(user) {
      const record = records.get(user);
      return record ? { data: record.data, rev: record.rev } : null;
    },

    async save(user, data, rev, purgeAt) {
      if ((records.get(user)?.rev ?? null) !== rev) {
        return false;
      }
      revision += 1;
      records.set(user, { data, rev: revision, purgeAt });
      return true;
    },

    async due(now, limit) {
      const due = [];
      for (const [user, { purgeAt }] of records) {
        if (purgeAt !== null && purgeAt <= now) {
          due.push({ user, purgeAt });
        }
      }
      due.sort((first, second) => first.purgeAt - second.purgeAt);
      return due.slice(0, limit).map(({ user }) => user);
    },

    async count(user, day, counters) {
      const key = JSON.stringify([user, day]);
      /** @type {CounterRow} */
      const row = rows.get(key) ?? { user, day };
      for (const [name, value] of Object.entries(counters)) {
        row[name] = Number(row[name] ?? 0) + value;
      }
      rows.set(key, row);
    },

    async counts({ user, from, to }) {
      return [...rows.values()]
        .filter(row => user === undefined || row.user === user)
        .filter(row => row.day >= from && row.day <= to)
        .map(row => ({ ...row }));
    },

    async forget(user) {
      records.delete(user);
      for (const [key, row] of rows) {
        if (row.user === user) {
          rows.delete(key);
        }
      }
    },
  };
}

/**
 * A model that gives the answers it was told to. A list is used in order, and after its end the
 * model finds nothing new; a function is asked every time.
 *
 * @param {import('./testing.js').Script} [script]
 * @returns {import('./testing.js').ScriptedModel}
 */
export function scriptedModel(script = []) {
  const queue = Array.isArray(script) ? [...script] : [];
  /** @type {import('./index.js').ModelRequest[]} */
  const requests = [];

  /** @type {import('./index.js').Model} */
  async function model(request) {
    requests.push(request);
    const reply = typeof script === 'function' ? await script(request) : queue.shift() ?? NOTHING_NEW;
    if (reply instanceof Error) {
      throw reply;
    }
    return typeof reply === 'string' ? { text: reply, tokensIn: 0, tokensOut: 0 } : reply;
  }

  return Object.assign(model, { requests });
}
