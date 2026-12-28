// @ts-check
// The two operations around an answer of the assistant. Neither throws because of the store,
// the model or the core.
import { changeCounts } from './counters.js';
import { withDeadline } from './deadline.js';
import { MemoryError, badInput, failureCode } from './errors.js';

/**
 * @typedef {import('./index.js').RecallResult} RecallResult
 * @typedef {import('./index.js').LearnResult} LearnResult
 * @typedef {import('./index.js').LearnOptions} LearnOptions
 * @typedef {import('./index.js').Asked} Asked
 * @typedef {import('./protocol.js').Context} Context
 * @typedef {import('./protocol.js').Increments} Increments
 * @typedef {{ tokensIn: number, tokensOut: number }} Spent
 */

/**
 * One call of the model.
 *
 * @param {Context} context
 * @param {{ system: string, user: string, schema?: string }} prompt
 * @param {AbortSignal} signal
 * @param {Spent} spent filled with the tokens of the call, so they count even if it fails later
 * @returns {Promise<string>}
 */
export async function askModel(context, prompt, signal, spent) {
  let reply;
  try {
    reply = await context.model({
      system: prompt.system, user: prompt.user, schema: prompt.schema, signal,
    });
  } catch {
    throw new MemoryError('model');
  }
  spent.tokensIn += reply?.tokensIn || 0;
  spent.tokensOut += reply?.tokensOut || 0;
  if (typeof reply?.text !== 'string') {
    throw new MemoryError('model');
  }
  return reply.text;
}

/**
 * @param {Context} context
 * @param {string} user
 * @param {{ message: string, signal?: AbortSignal }} options
 * @returns {Promise<RecallResult>}
 */
export async function recall(context, user, options) {
  const { message, signal } = options ?? {};
  if (typeof message !== 'string') {
    throw badInput('message must be a string');
  }
  const { records, counters, invoke, limits, now } = context;
  const started = now();
  /** @type {RecallResult} */
  let result = { block: '', used: [], total: 0, error: null };
  let stale = false;
  try {
    const reply = await withDeadline(limits.recallMs, signal, async deadline => {
      const record = await records.load(user);
      // Too late for an answer: do not spend a call of the core on it.
      if (deadline.aborted) {
        throw new MemoryError('aborted');
      }
      return invoke('recall', record?.state ?? null, { message });
    });
    result = { block: reply.block, used: reply.used, total: reply.total, error: null };
    stale = reply.stale;
  } catch (error) {
    result.error = failureCode(error);
  }

  /** @type {Increments} */
  const increments = {
    answers: 1,
    withMemory: result.block ? 1 : 0,
    recallMs: Math.max(0, now() - started),
  };
  if (result.error) {
    increments[`failed_${result.error}`] = 1;
  }
  // The result is ready: nothing from here on is inside `recallMs`.
  const jobs = [counters.count(user, increments)];
  if (stale) {
    // A cleaning that fails is done by a later call, or by `purge`.
    jobs.push(records.clean(user, false).then(() => {}, () => {}));
  }
  await counters.defer(Promise.all(jobs));
  return result;
}

/**
 * @param {Asked | null} asked
 * @returns {LearnResult}
 */
function nothingLearned(asked) {
  return { changes: [], refused: [], asked, error: null };
}

/**
 * @param {Context} context
 * @param {string} user
 * @param {Required<Omit<LearnOptions, 'signal'>>} input
 * @param {AbortSignal} signal
 * @param {Spent} spent
 * @returns {Promise<LearnResult>}
 */
async function learnOnce(context, user, input, signal, spent) {
  const { records, invoke } = context;
  const { message, before, from, people } = input;
  const first = await records.load(user);
  const seen = first?.state ?? null;
  const common = { message, people, rules: context.rulesFor(user) };
  const prompt = await invoke('prepare', seen, { ...common, before, schema: true });
  if (seen?.on === false) {
    return nothingLearned(prompt.asked);
  }
  if (signal.aborted) {
    throw new MemoryError('aborted');
  }
  const answer = await askModel(context, prompt, signal, spent);

  return records.update(user, async record => {
    // Removed while the model was thinking: it stays removed.
    if (first && !record) {
      return { value: nothingLearned(prompt.asked) };
    }
    const state = record?.state ?? null;
    const reply = await invoke('apply', state, { ...common, answer, seen, from });
    const dropped = state !== null && state.log.length > reply.state.log.length;
    const { changes, refused, asked } = reply;
    return {
      value: { changes, refused, asked, error: null },
      write: changes.length > 0 || dropped ? reply : undefined,
    };
  }, signal);
}

/**
 * @param {Context} context
 * @param {string} user
 * @param {LearnOptions} options
 * @returns {Promise<LearnResult>}
 */
export async function learn(context, user, options) {
  const { message, before = '', from = '', people = [], signal } = options ?? {};
  if (typeof message !== 'string' || typeof before !== 'string' || typeof from !== 'string') {
    throw badInput('message, before and from must be strings');
  }
  if (!Array.isArray(people)) {
    throw badInput('people must be a list');
  }
  const { counters, limits, now } = context;
  const started = now();
  const spent = { tokensIn: 0, tokensOut: 0 };
  /** @type {LearnResult} */
  let result;
  try {
    const input = { message, before, from, people };
    result = await withDeadline(limits.learnMs, signal, deadline => {
      return learnOnce(context, user, input, deadline, spent);
    });
  } catch (error) {
    result = { ...nothingLearned(null), error: failureCode(error) };
  }

  /** @type {Increments} */
  const increments = {
    learns: 1,
    learnMs: Math.max(0, now() - started),
    ...spent,
    ...changeCounts(result.changes),
  };
  if (result.error) {
    increments[`failed_${result.error}`] = 1;
  }
  await counters.defer(counters.count(user, increments));
  return result;
}
