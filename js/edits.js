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
 * @typedef {import('./protocol.js').Work} Work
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
  const { records, counters, invoke } = context;

  /**
   * @param {Work} work
   * @param {Increments} increments
   */
  function count(work, increments) {
    return counters.defer(counters.count(work, increments));
  }

  /**
   * One change by hand: apply it to a fresh read and save.
   *
   * @param {Work} work
   * @param {'add' | 'edit' | 'remove' | 'drop'} operation
   * @param {Record<string, unknown>} args
   * @param {boolean} [begins] whether it needs a record that is there
   */
  function apply(work, operation, args, begins) {
    return records.update(work, async record => {
      const reply = await invoke(operation, record?.state ?? null, args);
      return { value: reply.changes, write: reply };
    }, { begins });
  }

  /**
   * The same, and count it.
   *
   * @param {'edit' | 'remove' | 'drop'} operation
   * @param {Record<string, unknown>} args
   * @param {boolean} [begins]
   */
  async function change(operation, args, begins) {
    return changeIn(records.start(user), operation, args, begins);
  }

  /**
   * @param {Work} work
   * @param {'edit' | 'remove' | 'drop'} operation
   * @param {Record<string, unknown>} args
   * @param {boolean} [begins]
   */
  async function changeIn(work, operation, args, begins) {
    const changes = await apply(work, operation, args, begins);
    await count(work, changeCounts(changes));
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
        const detail = 'the core is too old for this call; no note was changed';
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
    // Written before a `clear`, the note must not come after it.
    const work = records.start(user, { exact: true });
    const found = await records.find(work);
    const rules = context.rulesFor(user);
    const plain = { text, rules, people, group: '', person: '' };
    // A dry run: a note the core refuses, a password for one, must not reach the model.
    await invoke('add', found?.state ?? null, plain);
    const state = found?.state ?? await records.create(work);
    const prompt = await invoke('sort', state, { text, rules, people, schema: true });
    const spent = { tokensIn: 0, tokensOut: 0 };
    const answer = await sortAnswer(context, prompt, spent);
    try {
      const changes = await place(work, plain, answer);
      await count(work, { ...spent, ...changeCounts(changes) });
      return { changes };
    } catch (error) {
      // The model was paid for all the same.
      await count(work, spent.tokensIn || spent.tokensOut ? spent : {});
      throw error;
    }
  }

  /**
   * Adds a note where the model puts it, or without a place when its answer cannot be read.
   *
   * @param {Work} work
   * @param {{ text: string, rules: unknown, people: Person[], group: string, person: string }} plain
   * @param {string | null} answer
   */
  async function place(work, plain, answer) {
    if (answer !== null) {
      const { text, rules, people } = plain;
      try {
        return await apply(work, 'add', { text, rules, people, answer });
      } catch (error) {
        if (!(error instanceof MemoryError && error.code === 'answer')) {
          throw error;
        }
      }
    }
    return apply(work, 'add', plain);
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
      const work = records.start(user);
      const args = { notes: list.map(asSent), rules: context.rulesFor(user), people };
      // Nothing is counted: an import is the doing of neither the model nor the person.
      const results = await records.update(work, async record => {
        const reply = await invokeImport(record?.state ?? null, args);
        const taken = reply.results.some(result => result.reason === null);
        return { value: reply.results, write: taken ? reply : undefined };
      }, { begins: true });
      return { results };
    },

    async edit(id, text, group) {
      checkId(id);
      if (typeof text !== 'string' || (group !== undefined && typeof group !== 'string')) {
        throw badInput('text and group must be strings');
      }
      const work = records.start(user);
      return changeIn(work, 'edit', { id, text, group, rules: context.rulesFor(user) });
    },

    async remove(id) {
      checkId(id);
      return change('remove', { id });
    },

    async clear() {
      const work = records.start(user);
      const removed = await records.update(work, async record => {
        const reply = await invoke('clear', record?.state ?? null);
        return { value: record?.state.notes.length ?? 0, write: reply };
      }, { begins: true });
      await count(work, removed > 0 ? { edited: removed } : {});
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
      const work = records.start(user);
      const result = await records.update(work, async record => {
        const reply = await invoke('undo', record?.state ?? null, { n: numbers });
        const { undone, refused } = reply;
        return { value: { undone, refused }, write: undone.length > 0 ? reply : undefined };
      });
      await count(work, undoCounts(result.undone));
      return result;
    },

    async drop(from) {
      if (!isListOfStrings(from)) {
        throw badInput('drop takes a list of conversation ids');
      }
      // Saved even when no note goes: it stops a learn from one of these conversations.
      return from.length === 0 ? { changes: [] } : change('drop', { from }, true);
    },

    async enabled() {
      return (await records.read(user))?.on ?? true;
    },

    async setEnabled(on, { clear = false } = {}) {
      if (typeof on !== 'boolean' || typeof clear !== 'boolean') {
        throw badInput('setEnabled takes true or false');
      }
      const work = records.start(user);
      const result = await records.update(work, async record => {
        let state = record?.state ?? null;
        const value = {
          turned: (state?.on ?? true) !== on,
          removed: clear ? state?.notes?.length ?? 0 : 0,
        };
        if (clear) {
          state = (await invoke('clear', state)).state;
        }
        return { value, write: await invoke('switch', state, { on }) };
      }, { begins: true });
      /** @type {Increments} */
      const increments = result.removed > 0 ? { edited: result.removed } : {};
      if (result.turned) {
        increments[on ? 'turnedOn' : 'turnedOff'] = 1;
      }
      await count(work, increments);
    },

    forget: () => records.forget(user),
  };

  return edits;
}
