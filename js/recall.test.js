import assert from 'node:assert/strict';
import test from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';
import { fakeCore } from './fake-core.js';
import { DAY, START, adds, counters, fixture, gate, saved } from './fixture.js';
import { memoryStore } from './testing.js';

/** A memory with one note whose log entry is two days old. */
async function withOldEntry(options) {
  const made = fixture({ script: [adds('Любит вестерны')], ...options });
  await made.user.learn({ message: 'Люблю вестерны' });
  made.clock.time += 2 * DAY;
  return made;
}

test('recall gives the block and counts the answer', async () => {
  const { user, store } = fixture({ script: [adds('Любит вестерны')] });
  const nothing = await user.recall({ message: 'Кино' });
  assert.deepEqual(nothing, { block: '', used: [], total: 0, error: null });
  await user.learn({ message: 'Люблю вестерны' });
  const result = await user.recall({ message: 'Что посмотреть?' });
  assert.deepEqual(result.used, [{ id: 1, text: 'Любит вестерны' }]);
  assert.equal(result.block, '[1] Любит вестерны');
  const count = await counters(store);
  assert.deepEqual([count.answers, count.withMemory], [2, 1]);
});

test('a store that hangs does not hold recall', async () => {
  const store = memoryStore();
  store.load = () => new Promise(() => {});
  const { user } = fixture({ store, limits: { recallMs: 5 } });
  const result = await user.recall({ message: 'A book' });
  assert.deepEqual(result, { block: '', used: [], total: 0, error: 'timeout' });
  assert.equal((await counters(store)).failed_timeout, 1);
});

test('recall never throws for the store or the core', async () => {
  const failing = async () => {
    throw new Error('down');
  };
  const store = { ...memoryStore(), load: failing, count: failing };
  assert.equal((await fixture({ store }).user.recall({ message: 'x' })).error, 'store');
  assert.equal((await fixture({ core: { call: failing } }).user.recall({ message: 'x' })).error, 'core');
  const aborted = await fixture().user.recall({ message: 'x', signal: AbortSignal.abort() });
  assert.equal(aborted.error, 'aborted');
  await assert.rejects(fixture().user.recall({}), { code: 'input' });
});

test('old entries are pruned after recall, without a new epoch', async () => {
  const { user, store } = await withOldEntry();
  const before = await saved(store);
  await user.recall({ message: 'Кино' });
  const after = await saved(store);
  assert.deepEqual(after.log, []);
  assert.equal(after.epoch, before.epoch);
  assert.deepEqual(await store.due(Number.MAX_SAFE_INTEGER, 5), []);
});

test('a learn running beside the pruning still writes', async () => {
  const answers = gate();
  const script = () => answers.promise;
  const { user, store, clock } = await withOldEntry({ script: [adds('Любит вестерны')] });
  const second = fixture({ store, script, now: () => clock.time });
  const learning = second.user.learn({ message: 'Читаю стихи' });
  await sleep(5);
  await user.recall({ message: 'Кино' });
  answers.open(adds('Читает стихи'));
  assert.equal((await learning).changes.length, 1);
  assert.equal((await saved(store)).notes.length, 2);
});

test('cleaning is outside recallMs and waited for without waitUntil', async () => {
  const store = memoryStore();
  const { user, clock } = await withOldEntry({ store, limits: { recallMs: 20 } });
  const save = store.save;
  let finished = false;
  store.save = async (...args) => {
    await sleep(60);
    finished = true;
    return save(...args);
  };
  clock.time += 1;
  const result = await user.recall({ message: 'Кино' });
  assert.equal(result.error, null);
  assert.equal(result.total, 1);
  assert.equal(finished, true);
});

test('with waitUntil recall answers before the cleaning and the counters', async () => {
  const store = memoryStore();
  const jobs = [];
  const { user } = await withOldEntry({ store, waitUntil: job => jobs.push(job) });
  await Promise.all(jobs.splice(0));
  const save = store.save;
  const held = gate();
  store.save = async (...args) => {
    await held.promise;
    return save(...args);
  };
  const result = await user.recall({ message: 'Кино' });
  assert.equal(result.total, 1);
  assert.equal((await saved(store)).log.length, 1);
  assert.equal(jobs.length, 1);
  held.open();
  await jobs[0];
  assert.deepEqual((await saved(store)).log, []);
  assert.equal((await counters(store)).answers, 1);
});

test('a cleaning that fails does not spoil the answer', async () => {
  const store = memoryStore();
  const { user } = await withOldEntry({ store });
  store.save = async () => {
    throw new Error('down');
  };
  const result = await user.recall({ message: 'Кино' });
  assert.deepEqual([result.error, result.total], [null, 1]);
});

test('purge cleans the records that are due, a batch at a time', async () => {
  const { memory, store, clock } = fixture();
  for (const id of ['first', 'second', 'third']) {
    await memory.forUser(id).notes.add('Reads poetry');
    clock.time += 1000;
  }
  assert.deepEqual(await memory.purge(), { cleaned: 0, failed: 0, more: false });
  clock.time = START + 2 * DAY;
  assert.deepEqual(await memory.purge({ limit: 2 }), { cleaned: 2, failed: 0, more: true });
  assert.deepEqual(await memory.purge({ limit: 2 }), { cleaned: 1, failed: 0, more: false });
  assert.deepEqual((await saved(store, 'third')).log, []);
  assert.deepEqual(await store.due(clock.time, 5), []);
});

test('purge counts a record it cannot clean and goes on', async () => {
  const { memory, store, clock } = fixture();
  await store.save('damaged', 'not JSON', null, START);
  await memory.forUser('reader').notes.add('Reads poetry');
  clock.time += 2 * DAY;
  assert.deepEqual(await memory.purge(), { cleaned: 1, failed: 1, more: false });
  assert.equal((await store.load('damaged')).data, 'not JSON');
});

test('purge saves a due record even when there is nothing to drop', async () => {
  const { memory, store } = fixture({ core: fakeCore() });
  await memory.forUser('reader').notes.add('Reads poetry');
  const record = await store.load('reader');
  // The date kept beside the record is wrong: it says the record is due.
  await store.save('reader', record.data, record.rev, START);
  assert.deepEqual(await memory.purge(), { cleaned: 1, failed: 0, more: false });
  assert.deepEqual(await store.due(START, 5), []);
});

test('purge throws when it cannot ask what is due', async () => {
  const store = { ...memoryStore(), due: async () => Promise.reject(new Error('down')) };
  const { memory } = fixture({ store });
  await assert.rejects(memory.purge(), { code: 'store' });
  await assert.rejects(memory.purge({ limit: 0 }), { code: 'input' });
});
