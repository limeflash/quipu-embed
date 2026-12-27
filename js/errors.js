// @ts-check

/**
 * @typedef {import('./index.js').ErrorCode} ErrorCode
 * @typedef {import('./index.js').RefusalCode} RefusalCode
 * @typedef {import('./index.js').MemoryErrorCode} MemoryErrorCode
 */

/** @type {readonly ErrorCode[]} */
const FAILURES = [
  'state', 'newer', 'contract', 'answer', 'timeout', 'aborted', 'conflict', 'store', 'model', 'core',
  'input', 'unsupported',
];

/** @type {readonly RefusalCode[]} */
const REFUSALS = [
  'quote', 'id', 'text', 'long', 'secret', 'known', 'forgotten', 'full', 'shape', 'stale', 'date',
];

export class MemoryError extends Error {
  /**
   * @param {MemoryErrorCode} code
   * @param {string} [detail] never the text of a note, a message or an answer
   */
  constructor(code, detail) {
    super(detail ? `Memory error: ${code} (${detail})` : `Memory error: ${code}`);
    this.name = 'MemoryError';
    /** @readonly */
    this.code = code;
  }
}

/** @param {string} detail */
export function badInput(detail) {
  return new MemoryError('input', detail);
}

/**
 * The `error` of a recall or a learn, whatever was thrown.
 *
 * @param {unknown} thrown
 * @returns {ErrorCode}
 */
export function failureCode(thrown) {
  const code = thrown instanceof MemoryError ? thrown.code : undefined;
  return FAILURES.find(known => known === code) ?? 'core';
}

/**
 * A code the core sent. One this version does not know is `core`.
 *
 * @param {unknown} code
 * @returns {MemoryErrorCode}
 */
export function coreCode(code) {
  return [...FAILURES, ...REFUSALS].find(known => known === code) ?? 'core';
}
