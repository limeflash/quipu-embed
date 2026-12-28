// @ts-check

/**
 * @typedef {import('./index.js').Change} Change
 * @typedef {import('./protocol.js').Increments} Increments
 */

/** @type {Record<Change['do'], string>} */
const MADE_BY_MODEL = { add: 'added', replace: 'replaced', remove: 'removed' };

/**
 * @param {string[]} names
 * @returns {Increments}
 */
function tally(names) {
  /** @type {Increments} */
  const counts = {};
  for (const name of names) {
    counts[name] = (counts[name] ?? 0) + 1;
  }
  return counts;
}

/**
 * What the model did is counted apart from what the person did by hand.
 *
 * @param {Change[]} changes
 * @returns {Increments}
 */
export function changeCounts(changes) {
  return tally(changes.map(change => (change.by === 'model' ? MADE_BY_MODEL[change.do] : 'edited')));
}

/**
 * @param {Change[]} undone
 * @returns {Increments}
 */
export function undoCounts(undone) {
  return tally(undone.map(change => (change.by === 'model' ? 'undone' : 'edited')));
}

/**
 * @param {object} options
 * @param {import('./index.js').Store} options.store
 * @param {(time: number) => string} options.dayOf
 * @param {() => number} options.now
 * @param {(job: Promise<void>) => void} [options.waitUntil]
 * @returns {import('./protocol.js').Counters}
 */
export function createCounters({ store, dayOf, now, waitUntil }) {
  return {
    async count(work, increments) {
      if (Object.keys(increments).length === 0 || work.forgotten()) {
        return;
      }
      try {
        await store.count(work.user, dayOf(now()), increments);
      } catch {
        // Statistics never break an answer.
      }
    },

    async defer(job) {
      const done = job.then(() => {});
      if (!waitUntil) {
        return done;
      }
      try {
        waitUntil(done);
      } catch {
        // The job runs anyway.
      }
    },
  };
}
