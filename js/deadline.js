// @ts-check
import { MemoryError } from './errors.js';

/**
 * Runs `work` for at most `ms`, or until the caller's signal fires. Work that ignores its own
 * signal is left behind: the race has already subscribed to it, so a late failure is not unhandled.
 *
 * @template T
 * @param {number} ms
 * @param {AbortSignal | undefined} signal
 * @param {(signal: AbortSignal) => Promise<T>} work
 * @returns {Promise<T>}
 */
export async function withDeadline(ms, signal, work) {
  if (signal?.aborted) {
    throw new MemoryError('aborted');
  }
  const controller = new AbortController();
  /** @type {(code: 'aborted' | 'timeout') => void} */
  let stop = () => {};
  /** @type {Promise<never>} */
  const stopped = new Promise((_, reject) => {
    stop = code => {
      // Reject first, so that the reason is this one and not what the work says when aborted.
      reject(new MemoryError(code));
      controller.abort();
    };
  });
  const onAbort = () => stop('aborted');
  const timer = setTimeout(() => stop('timeout'), ms);
  signal?.addEventListener('abort', onAbort, { once: true });
  try {
    return await Promise.race([stopped, work(controller.signal)]);
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener('abort', onAbort);
  }
}
