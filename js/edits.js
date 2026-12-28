// @ts-check
// What the person does by hand. Unlike recall and learn, these throw.
import { askModel } from './answering.js';
import { changeCounts, undoCounts } from './counters.js';
import { withDeadline } from './deadline.js';
import { MemoryError, badInput } from './errors.js';

/**
 * @typedef {import('./index.js').UserMemory} UserMemory
 * @typedef {import('./index.js').Person} Person
 * @typedef {import('./index.js').ImportNote} ImportNote
 * @typedef {import('./index.js').State} State
 * @typedef {import('./protocol.js').Context} Context
 * @typedef {import('./protocol.js').Increments} Increments
 */

/** @param {unknown} id */
function checkId(id) {
  if (!Number.isSafeInteger(id)) {
    throw badInput('a note id must be an integer');
  }
}

/** @param {unknown} list */
function isListOfStrings(list) {
  return Array.isArray(list) && list.every(item => typeof item === 'string');
}

/**
 * Only what the core reads, in a form that JSON keeps: one bad item must not stop the others. JSON
 * writes NaN as null, which says that the date is not known, and throws at some other values.
 *
 * @param {ImportNote} note
 */
function asSent(note) {
  /** @param {unknown} value */
  const word = value => (typeof value === 'string' || (value ?? null) === null ? value : 0);
  const { text, group, person, created } = note ?? {};
  const dated = (created ?? null) === null || Number.isFinite(created);
  return {
    text: word(text), group: word(group), person: word(person), created: dated ? created : 'wrong',
  };
}

/**
 * Asks the model for the group and the person of a note. Null when it gives no answer in time.
 *
 * @param {Context} context
 * @param {{ system: string, user: string, schema?: string }} prompt
 * @param {{ tokensIn: number, tokensOut: number }} spent
 * @returns {Promise<string | null>}
 */
async function sortAnswer(context, prompt, spent) {
  try {
    return await withDeadline(context.limits.learnMs, undefined, signal => {
      return askModel(context, prompt, signal, spent);
    });
  } catch {
    return null;
  }
}

/**
 * @param {Context} context
 * @param {string} user
 */
export function createEdits(context, user) {
  const { records, counters, invoke, store } = context;

  /** @param {Increments} increments */
  function count(increments) {
    return counters.defer(counters.count(user, increments));
  }

  /**
   * One change by hand: apply it to a fresh read, save, count.
   *
   * @param {'add' | 'edit' | 'remove' | 'drop'} operation
   * @param {Record<string, unknown>} args
   * @param {Increments} [more]
   */
  async function change(operation, args, more) {
    const changes = await records.update(user, async record => {
      const reply = await invoke(operation, record?.state ?? null, args);
      return { value: reply.changes, write: reply };
    });
    await count({ ...more, ...changeCounts(changes) });
    return { changes };
  }

  /**
   * From a core too old to know the call, `input` is not a mistake of the caller.
   *
   * @param {State | null} state
   * @param {Record<string, unknown>} args
   */
  async function invokeImport(state, args) {
    try {
      return await invoke('import', state, args);
    } catch (error) {
      const refused = error instanceof MemoryError && error.code === 'input';
      if (refused && !await invoke.canImport()) {
        const detail = 'the core is too old for this call; nothing was changed';
        throw new MemoryError('unsupported', detail);
      }
      throw error;
    }
  }

  /**
   * @param {string} text
   * @param {{ people?: Person[] }} [options]
   */
  async function add(text, { people = [] } = {}) {
    if (typeof text !== 'string' || !Array.isArray(people)) {
      throw badInput('a note needs a text and a list of people');
    }
    const state = (await records.load(user))?.state ?? null;
    const rules = context.rulesFor(user);
    const plain = { text, rules, people, group: '', person: '' };
    // A dry run: a note the core refuses, a password for one, must not reach the model.
    await invoke('add', state, plain);
    const prompt = await invoke('sort', state, { text, rules, people, schema: true });
    const spent = { tokensIn: 0, tokensOut: 0 };
    const answer = await sortAnswer(context, prompt, spent);
    if (answer === null) {
      return change('add', plain, spent);
    }
    try {
      return await change('add', { text, rules, people, answer }, spent);
    } catch (error) {
      if (error instanceof MemoryError && error.code === 'answer') {
        return change('add', plain, spent);
      }
      throw error;
    }
  }

  /** @type {UserMemory['notes']} */
  const notes = {
    async list() {
      return (await records.read(user))?.notes ?? [];
    },

    export() {
      return records.read(user);
    },

    add,

    async import(list, { people = [] } = {}) {
      if (!Array.isArray(list) || !Array.isArray(people)) {
        throw badInput('import takes a list of notes and a list of people');
      }
      if (list.length === 0) {
        return { results: [] };
      }
      const args = { notes: list.map(asSent), rules: context.rulesFor(user), people };
      // Nothing is counted: an import is the doing of neither the model nor the person.
      const results = await records.update(user, async record => {
        const reply = await invokeImport(record?.state ?? null, args);
        const taken = reply.results.some(result => result.reason === null);
        return { value: reply.results, write: taken ? reply : undefined };
      });
      return { results };
    },

    async edit(id, text, group) {
      checkId(id);
      if (typeof text !== 'string' || (group !== undefined && typeof group !== 'string')) {
        throw badInput('text and group must be strings');
      }
      return change('edit', { id, text, group, rules: context.rulesFor(user) });
    },

    async remove(id) {
      checkId(id);
      return change('remove', { id });
    },

    async clear() {
      const removed = await records.update(user, async record => {
        const reply = await invoke('clear', record?.state ?? null);
        return { value: record?.state.notes.length ?? 0, write: reply };
      });
      await count(removed > 0 ? { edited: removed } : {});
    },
  };

  /** @type {Omit<UserMemory, 'recall' | 'learn' | 'stats'>} */
  const edits = {
    notes,

    async undo(numbers) {
      if (!Array.isArray(numbers) || !numbers.every(number => Number.isSafeInteger(number))) {
        throw badInput('undo takes a list of change numbers');
      }
      if (numbers.length === 0) {
        return { undone: [], refused: [] };
      }
      const result = await records.update(user, async record => {
        const reply = await invoke('undo', record?.state ?? null, { n: numbers });
        const { undone, refused } = reply;
        return { value: { undone, refused }, write: undone.length > 0 ? reply : undefined };
      });
      await count(undoCounts(result.undone));
      return result;
    },

    async drop(from) {
      if (!isListOfStrings(from)) {
        throw badInput('drop takes a list of conversation ids');
      }
      // Saved even when no note goes: it stops a learn from one of these conversations.
      return from.length === 0 ? { changes: [] } : change('drop', { from });
    },

    async enabled() {
      return (await records.read(user))?.on ?? true;
    },

    async setEnabled(on, { clear = false } = {}) {
      if (typeof on !== 'boolean' || typeof clear !== 'boolean') {
        throw badInput('setEnabled takes true or false');
      }
      const result = await records.update(user, async record => {
        let state = record?.state ?? null;
        const value = {
          turned: (state?.on ?? true) !== on,
          removed: clear ? state?.notes?.length ?? 0 : 0,
        };
        if (clear) {
          state = (await invoke('clear', state)).state;
        }
        return { value, write: await invoke('switch', state, { on }) };
      });
      /** @type {Increments} */
      const increments = result.removed > 0 ? { edited: result.removed } : {};
      if (result.turned) {
        increments[on ? 'turnedOn' : 'turnedOff'] = 1;
      }
      await count(increments);
    },

    async forget() {
      try {
        await store.forget(user);
      } catch {
        throw new MemoryError('store');
      }
    },
  };

  return edits;
}
