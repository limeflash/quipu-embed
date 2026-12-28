import assert from 'node:assert/strict';
import test from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';
import { fakeCore } from './fake-core.js';
import { DAY, adds, counters, fixture, gate, saved } from './fixture.js';
import { memoryStore } from './testing.js';

/** A model that answers only when the test says so. */
function heldModel(answer) {
  const called = gate();
  const release = gate();
  const model = async () => {
    called.open();
    await release.promise;
    return { text: answer };
  };
  return { model, called: called.promise, release: release.open };
}

test('learn saves what the model proposed and reports it', async () => {
  const { user, store, model } = fixture({
    script: [{ text: adds('Не любит фильмы ужасов'), tokensIn: 30, tokensOut: 7 }],
  });
  const result = await user.learn({ message: 'Ужасы не люблю', before: 'Что посмотреть?', from: 'c1' });
  assert.equal(result.error, null);
  assert.deepEqual(result.changes.map(change => change.text), ['Не любит фильмы ужасов']);
  assert.deepEqual(result.refused, []);
  assert.equal(model.requests.length, 1);
  assert.equal((await saved(store)).notes.length, 1);
  const count = await counters(store);
  assert.deepEqual([count.learns, count.added, count.tokensIn, count.tokensOut], [1, 1, 30, 7]);
  assert.deepEqual(await store.due(Number.MAX_SAFE_INTEGER, 5), ['reader']);
});

test('nothing changed: nothing is saved but an empty record, once', async () => {
  const { user, store } = fixture();
  const result = await user.learn({ message: 'A film' });
  assert.deepEqual(result, { changes: [], refused: [], asked: null, error: null });
  const begun = await store.load('reader');
  assert.deepEqual(JSON.parse(begun.data).notes, []);
  assert.deepEqual(await store.due(Number.MAX_SAFE_INTEGER, 5), []);
  await user.learn({ message: 'A film' });
  assert.deepEqual(await store.load('reader'), begun);
});

test('old log entries are reason enough to save', async () => {
  const { user, store, clock } = fixture({ script: [adds('Reads poetry')] });
  await user.learn({ message: 'I read poetry' });
  clock.time += 2 * DAY;
  await user.learn({ message: 'Hello' });
  assert.deepEqual((await saved(store)).log, []);
});

test('memory switched off: the model is not asked', async () => {
  const { user, model } = fixture();
  await user.setEnabled(false);
  const result = await user.learn({ message: 'Запомни: я читаю фантастику' });
  assert.deepEqual(result, { changes: [], refused: [], asked: 'remember', error: null });
  assert.equal(model.requests.length, 0);
});

test('two learns at once keep both notes', async () => {
  const barrier = gate();
  let waiting = 0;
  const model = async ({ user }) => {
    waiting += 1;
    if (waiting === 2) {
      barrier.open();
    }
    await barrier.promise;
    return { text: adds(user) };
  };
  const { user, store } = fixture({ model });
  const results = await Promise.all([user.learn({ message: 'Книга' }), user.learn({ message: 'Кино' })]);
  assert.deepEqual(results.map(result => result.error), [null, null]);
  const texts = (await saved(store)).notes.map(note => note.text);
  assert.deepEqual(texts.sort(), ['Кино', 'Книга']);
});

test('clear during learn wins', async () => {
  const held = heldModel(adds('Watches westerns'));
  const { user, store } = fixture({ model: held.model });
  const learning = user.learn({ message: 'I watch westerns' });
  await held.called;
  await user.notes.clear();
  held.release();
  const result = await learning;
  assert.deepEqual(result.changes, []);
  assert.deepEqual(result.refused, [{ index: 0, reason: 'stale' }]);
  assert.deepEqual((await saved(store)).notes, []);
});

test('switching off during learn wins', async () => {
  const held = heldModel(adds('Watches westerns'));
  const { user, store } = fixture({ model: held.model });
  const learning = user.learn({ message: 'I watch westerns' });
  await held.called;
  await user.setEnabled(false);
  held.release();
  assert.deepEqual((await learning).changes, []);
  const state = await saved(store);
  assert.deepEqual([state.on, state.notes], [false, []]);
});

test('dropping the conversation during learn wins, even with no note to drop', async () => {
  const held = heldModel(adds('Watches westerns'));
  const { user, store } = fixture({ model: held.model });
  const learning = user.learn({ message: 'I watch westerns', from: 'c1' });
  await held.called;
  await user.drop(['c1']);
  held.release();
  assert.deepEqual((await learning).changes, []);
  assert.deepEqual((await saved(store)).notes, []);
});

test('a record removed during learn is not made again', async () => {
  const held = heldModel(adds('Watches westerns'));
  const { user, store } = fixture({ model: held.model });
  // Makes the record without asking the model.
  await user.setEnabled(true);
  const learning = user.learn({ message: 'I watch westerns' });
  await held.called;
  await user.forget();
  held.release();
  assert.deepEqual(await learning, { changes: [], refused: [], asked: null, error: null });
  assert.equal(await store.load('reader'), null);
});

test('three refused saves are a conflict and the model is asked once', async () => {
  const store = memoryStore();
  const { user, model } = fixture({ store, script: [adds('Reads poetry')] });
  let saves = 0;
  const refuse = async () => {
    saves += 1;
    return false;
  };
  // Without a record there is nothing to go on with, and the model is not paid for.
  const unsaved = fixture({ store: { ...store, save: refuse } });
  assert.equal((await unsaved.user.learn({ message: 'I read poetry' })).error, 'conflict');
  assert.deepEqual([saves, unsaved.model.requests.length], [3, 0]);

  await user.setEnabled(true);
  store.save = refuse;
  saves = 0;
  const result = await user.learn({ message: 'I read poetry' });
  assert.deepEqual([result.error, result.changes.length], ['conflict', 0]);
  assert.deepEqual([saves, model.requests.length], [3, 1]);
  assert.equal((await counters(store)).failed_conflict, 2);
});

test('a model that ignores the signal does not hold learn', async () => {
  let seen;
  const model = ({ signal }) => {
    seen = signal;
    return new Promise(() => {});
  };
  const { user } = fixture({ model, limits: { learnMs: 10 } });
  assert.equal((await user.learn({ message: 'A book' })).error, 'timeout');
  assert.equal(seen.aborted, true);
});

test('a model that fails late is not an unhandled rejection', async t => {
  const unhandled = [];
  const listener = reason => unhandled.push(reason);
  process.on('unhandledRejection', listener);
  t.after(() => process.off('unhandledRejection', listener));
  const model = () => sleep(30).then(() => Promise.reject(new Error('late')));
  const { user, store } = fixture({ model, limits: { learnMs: 5 } });
  assert.equal((await user.learn({ message: 'A book' })).error, 'timeout');
  await sleep(60);
  assert.deepEqual(unhandled, []);
  assert.deepEqual((await saved(store)).notes, []);
});

test('an answer that arrives after the deadline is not written', async () => {
  const model = () => sleep(30).then(() => ({ text: adds('Too late') }));
  const { user, store } = fixture({ model, limits: { learnMs: 5 } });
  assert.equal((await user.learn({ message: 'A book' })).error, 'timeout');
  await sleep(60);
  assert.deepEqual((await saved(store)).notes, []);
});

test('the signal of the caller stops learn, before or during the model', async () => {
  const held = heldModel(adds('Never'));
  const { user } = fixture({ model: held.model });
  const before = await user.learn({ message: 'A book', signal: AbortSignal.abort() });
  assert.equal(before.error, 'aborted');
  const controller = new AbortController();
  const learning = user.learn({ message: 'A book', signal: controller.signal });
  await held.called;
  controller.abort();
  assert.equal((await learning).error, 'aborted');
});

/** A core that fits and answers everything else with `call`. */
const standIn = call => ({
  call: request => (request.do === 'version' ? fakeCore().call(request) : call(request)),
});

test('each failure has its code, and nothing is written over a bad record', async () => {
  const failing = async () => {
    throw new Error('down');
  };
  const cases = [
    ['model', { model: failing }],
    ['model', { model: async () => ({ text: 42 }) }],
    ['model', { model: async () => undefined }],
    ['answer', { script: ['not JSON'] }],
    ['core', { core: { call: failing } }],
    ['core', { core: standIn(failing) }],
    ['core', { core: standIn(() => ({ ok: false, error: 'something new' })) }],
    ['store', { store: { ...memoryStore(), load: failing } }],
    ['store', { store: { ...memoryStore(), save: failing }, script: [adds('Reads poetry')] }],
  ];
  for (const [code, options] of cases) {
    const { user } = fixture(options);
    const result = await user.learn({ message: 'A book' });
    assert.deepEqual(result, { changes: [], refused: [], asked: null, error: code });
  }
  for (const data of ['not JSON', 'null', '{}', '[]']) {
    const store = memoryStore();
    await store.save('reader', data, null, null);
    const { user } = fixture({ store });
    assert.equal((await user.learn({ message: 'A book' })).error, 'state');
    assert.equal((await user.recall({ message: 'A book' })).error, 'state');
    await assert.rejects(user.notes.list(), { code: 'state' });
    await assert.rejects(user.notes.add('A new note'), { code: 'state' });
    await assert.rejects(user.setEnabled(false, { clear: true }), { code: 'state' });
    assert.equal((await store.load('reader')).data, data);
  }
});

test('wrong arguments of learn throw', async () => {
  const { user } = fixture();
  for (const options of [undefined, { message: 1 }, { message: 'x', people: 'Ann' }]) {
    await assert.rejects(user.learn(options), { code: 'input' });
  }
});

test('the person is asked about without a model and a store', async () => {
  const broken = { ...memoryStore(), load: () => assert.fail('the store is not needed') };
  const { memory, model } = fixture({ store: broken });
  assert.equal(await memory.asks('Запомни, что я люблю вестерны'), 'remember');
  assert.equal(await memory.asks('A film'), null);
  assert.equal(model.requests.length, 0);
  const core = fakeCore();
  const failing = fixture({ core: { call: input => (input.do === 'asks' ? null : core.call(input)) } });
  assert.equal(await failing.memory.asks('Remember this'), null);
});
