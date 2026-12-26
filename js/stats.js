// @ts-check
// Pure functions for periods and counters. A day is a calendar day written "YYYY-MM-DD";
// arithmetic on days is done in UTC, where every day has the same length.
import { badInput } from './errors.js';

/**
 * @typedef {import('./index.js').Note} Note
 * @typedef {import('./index.js').Totals} Totals
 * @typedef {import('./index.js').CounterRow} CounterRow
 * @typedef {{ from: string, to: string }} Span
 * @typedef {Span & { by: 'day' | 'month' }} Period
 */

const DAY_MS = 86_400_000;
const LONGEST_BY_DAY = 400;
const LATEST_CHANGED = 10;

const COUNTERS = [
  'answers', 'withMemory', 'added', 'replaced', 'removed', 'undone', 'edited', 'tokensIn',
  'tokensOut', 'recallMs', 'learnMs', 'learns', 'turnedOn', 'turnedOff',
];

/**
 * Throws at once for a time zone the platform does not know.
 *
 * @param {string} timeZone
 * @returns {(time: number) => string} the day of a moment in that zone
 */
export function createDayOf(timeZone) {
  /** @type {Intl.DateTimeFormat} */
  let format;
  try {
    format = new Intl.DateTimeFormat('en-US', {
      timeZone, year: 'numeric', month: '2-digit', day: '2-digit',
    });
  } catch {
    throw badInput('unknown time zone');
  }
  return time => {
    const parts = format.formatToParts(time);
    const part = (/** @type {string} */ type) => parts.find(found => found.type === type)?.value;
    return `${part('year')}-${part('month')}-${part('day')}`;
  };
}

/** @param {string} day */
function dayNumber(day) {
  return Date.parse(`${day}T00:00:00Z`) / DAY_MS;
}

/** @param {number} number */
function dayText(number) {
  return new Date(number * DAY_MS).toISOString().slice(0, 10);
}

/**
 * @param {unknown} day
 * @returns {day is string}
 */
function isDay(day) {
  if (typeof day !== 'string' || !/^\d{4}-\d{2}-\d{2}$/.test(day)) {
    return false;
  }
  const number = dayNumber(day);
  // The round trip rejects dates such as 30 February, which `Date.parse` rolls over.
  return Number.isFinite(number) && dayText(number) === day;
}

/** @param {Span} span */
function lengthOf(span) {
  return dayNumber(span.to) - dayNumber(span.from) + 1;
}

/**
 * @param {{ from?: unknown, to?: unknown, by?: unknown } | undefined} options
 * @returns {Period}
 */
export function readPeriod(options) {
  const { from, to, by = 'day' } = options ?? {};
  if (!from || !to) {
    throw badInput('the period is empty: from and to are required');
  }
  if (!isDay(from) || !isDay(to)) {
    throw badInput('from and to must be dates written YYYY-MM-DD');
  }
  if (by !== 'day' && by !== 'month') {
    throw badInput('by must be "day" or "month"');
  }
  if (from > to) {
    throw badInput('from is after to');
  }
  if (by === 'day' && lengthOf({ from, to }) > LONGEST_BY_DAY) {
    throw badInput(`a period by day is at most ${LONGEST_BY_DAY} days; use by "month"`);
  }
  return { from, to, by };
}

/**
 * The period of the same length that ends the day before.
 *
 * @param {Span} span
 * @returns {Span}
 */
export function previousPeriod(span) {
  const end = dayNumber(span.from) - 1;
  return { from: dayText(end - lengthOf(span) + 1), to: dayText(end) };
}

/** @param {Span} span */
export function daysOf(span) {
  const first = dayNumber(span.from);
  return Array.from({ length: lengthOf(span) }, (_, index) => dayText(first + index));
}

/** @param {Span} span */
export function monthsOf(span) {
  const months = [];
  let year = Number(span.from.slice(0, 4));
  let month = Number(span.from.slice(5, 7));
  for (;;) {
    const text = `${String(year).padStart(4, '0')}-${String(month).padStart(2, '0')}`;
    if (text > span.to.slice(0, 7)) {
      return months;
    }
    months.push(text);
    year += month === 12 ? 1 : 0;
    month = month === 12 ? 1 : month + 1;
  }
}

/**
 * @param {CounterRow[]} rows
 * @param {string[]} names every counter to show, so that the empty ones are zeros
 * @param {boolean} owner adds the number of distinct people
 * @returns {Totals}
 */
function sumRows(rows, names, owner) {
  /** @type {Record<string, number>} */
  const totals = Object.fromEntries(names.map(name => [name, 0]));
  for (const row of rows) {
    for (const name of names) {
      const value = row[name];
      totals[name] += typeof value === 'number' ? value : 0;
    }
  }
  if (owner) {
    totals.people = new Set(rows.map(row => row.user)).size;
  }
  return /** @type {Totals} */ (/** @type {unknown} */ (totals));
}

/**
 * The fixed counters and every `failed_<code>` found in the rows.
 *
 * @param {CounterRow[]} rows
 */
function counterNames(rows) {
  const failed = rows.flatMap(row => Object.keys(row).filter(name => name.startsWith('failed_')));
  return [...COUNTERS, ...new Set(failed)];
}

/**
 * @param {CounterRow[]} rows of the period
 * @param {CounterRow[]} earlier rows of the period before it
 * @param {Period} period
 * @param {boolean} owner
 */
export function summarize(rows, earlier, period, owner) {
  const names = counterNames([...rows, ...earlier]);
  const { from, to, by } = period;
  const keys = by === 'month' ? monthsOf(period) : daysOf(period);
  /** @type {Map<string, CounterRow[]>} */
  const buckets = new Map(keys.map(key => [key, []]));
  for (const row of rows) {
    buckets.get(by === 'month' ? row.day.slice(0, 7) : row.day)?.push(row);
  }
  return {
    from,
    to,
    by,
    totals: sumRows(rows, names, owner),
    previous: sumRows(earlier, names, owner),
    series: keys.map(key => ({ [by]: key, ...sumRows(buckets.get(key) ?? [], names, owner) })),
  };
}

/**
 * @param {number} part
 * @param {number} whole
 */
function rate(part, whole) {
  return whole > 0 ? part / whole : null;
}

/** @param {Totals} totals */
export function ratesOf(totals) {
  const failed = Object.entries(totals)
    .filter(([name]) => name.startsWith('failed_'))
    .reduce((sum, [, value]) => sum + value, 0);
  return {
    withMemory: rate(totals.withMemory, totals.answers),
    undone: rate(totals.undone, totals.added + totals.replaced + totals.removed),
    failed: rate(failed, totals.learns + totals.answers),
  };
}

/**
 * What a person's statistics say about the notes themselves.
 *
 * @param {Note[]} notes
 */
export function describeNotes(notes) {
  /** @type {Record<string, number>} */
  const groups = {};
  for (const note of notes) {
    groups[note.group] = (groups[note.group] ?? 0) + 1;
  }
  const changed = notes
    .filter(note => note.before !== null)
    .sort((first, second) => second.changed - first.changed)
    .slice(0, LATEST_CHANGED);
  return { notes: { total: notes.length, groups }, changed };
}
