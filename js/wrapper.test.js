// What the person does by hand, and createMemory itself.
import assert from 'node:assert/strict';
import test from 'node:test';
import { fakeCore } from './fake-core.js';
import { START, adds, counters, fixture, saved } from './fixture.js';
import { MemoryError, createMemory } from './index.js';
import { memoryStore, scriptedModel } from './testing.js';

/** A store that says how many saves it was given. */
function countingStore() {
  const store = memoryStore();
  const counted = { ...store, saves: 0 };
  counted.save = (...args) => {
    counted.saves += 1;
    return store.save(...args);
  };
  return counted;
}

test('the user id must not be empty, and the owner cannot read notes', () => {
  const { memory } = fixture();
  for (const id of ['', ' ', null, undefined, 3]) {
    assert.throws(() => memory.forUser(id), { name: 'MemoryError', code: 'input' });
  }
  assert.deepEqual(Object.keys(memory.admin), ['stats']);
});

test('createMemory refuses an unknown time zone and missing parts', () => {
  const store = memoryStore();
  const model = scriptedModel();
  const core = fakeCore();
  assert.throws(() => createMemory({ store, model, core, timeZone: 'Nowhere/City' }), MemoryError);
  assert.throws(() => createMemory({ store, model }), { code: 'input' });
});

test('the person adds, edits, removes and lists notes', async () => {
  const { user, store } = fixture();
  assert.deepEqual(await user.notes.list(), []);
  assert.equal(await user.notes.export(), null);
  const added = await user.notes.add('Читает фантастику');
  assert.deepEqual(added.changes.map(change => [change.do, change.by]), [['add', 'user']]);
  await user.notes.edit(1, 'Читает только фантастику');
  const [edited] = await user.notes.list();
  assert.deepEqual([edited.text, edited.before], ['Читает только фантастику', null]);
  await user.notes.remove(1);
  assert.deepEqual((await user.notes.export()).notes, []);
  await assert.rejects(user.notes.remove(9), { code: 'id' });
  await assert.rejects(user.notes.edit('1', 'x'), { code: 'input' });
  const count = await counters(store);
  assert.equal(count.edited, 3);
  assert.equal(count.added, undefined);
});

test('counters tell the model from the hand', async () => {
  const replaceAndRemove = JSON.stringify({
    changes: [{ do: 'replace', id: 1, text: 'Reads prose' }, { do: 'remove', id: 2 }],
  });
  const script = [adds('Reads poetry', 'Has a server'), replaceAndRemove];
  const { user, store } = fixture({ script });
  await user.learn({ message: 'I read poetry' });
  const second = await user.learn({ message: 'Prose now' });
  await user.undo(second.changes.map(change => change.n));
  const byHand = await fixture({ store }).user.notes.add('Watches films');
  await user.undo(byHand.changes.map(change => change.n));
  const count = await counters(store);
  assert.deepEqual(
    [count.added, count.replaced, count.removed, count.undone, count.edited],
    [2, 1, 1, 2, 2],
  );
});

test('notes.add takes the group and the tokens from the model', async () => {
  const script = [{ text: '{"group":"taste"}', tokensIn: 5, tokensOut: 2 }];
  const { user, store } = fixture({ script });
  const { changes } = await user.notes.add('Loves westerns');
  assert.equal(changes[0].group, 'taste');
  const count = await counters(store);
  assert.deepEqual([count.tokensIn, count.tokensOut], [5, 2]);
});

test('notes.add goes on without a group when the model fails or is slow', async () => {
  const models = [
    () => new Promise(() => {}),
    async () => Promise.reject(new Error('down')),
    async () => ({ text: null }),
  ];
  for (const model of models) {
    const { user } = fixture({ model, limits: { learnMs: 5 } });
    const { changes } = await user.notes.add('Loves westerns');
    assert.deepEqual([changes[0].text, changes[0].group], ['Loves westerns', '']);
  }
});

test('notes.add goes on when the core cannot read the reply to sort', async () => {
  const inner = fakeCore();
  const core = {
    call: input => (input.answer === undefined ? inner.call(input) : { ok: false, error: 'answer' }),
  };
  const { user } = fixture({ core, script: ['gibberish'] });
  assert.equal((await user.notes.add('Loves westerns')).changes.length, 1);
});

test('a note the core refuses is not sent to the model', async () => {
  const { user, model, store } = fixture();
  await assert.rejects(user.notes.add('password 1234'), { code: 'secret' });
  assert.equal(model.requests.length, 0);
  assert.equal(await store.load('reader'), null);
});

test('rules may depend on the person', async () => {
  const inner = fakeCore();
  const seen = [];
  const core = {
    call(input) {
      if (input.do === 'add') {
        seen.push(input.rules.fallback);
      }
      return inner.call(input);
    },
  };
  const { user } = fixture({ core, rules: id => ({ fallback: `group of ${id}` }) });
  await user.notes.add('Loves westerns');
  // The dry run and the change itself.
  assert.deepEqual(seen, ['group of reader', 'group of reader']);
});

test('switching off with clear is one save', async () => {
  const store = countingStore();
  const { user } = fixture({ store });
  await user.notes.add('Loves westerns');
  await user.notes.add('Reads poetry');
  store.saves = 0;
  await user.setEnabled(false, { clear: true });
  assert.equal(store.saves, 1);
  assert.deepEqual([await user.enabled(), await user.notes.list()], [false, []]);
  const count = await counters(store);
  assert.deepEqual([count.turnedOff, count.edited], [1, 4]);
});

test('clear without a record still saves the choice', async () => {
  const { user, store } = fixture();
  await user.setEnabled(false, { clear: true });
  assert.equal((await saved(store)).on, false);
});

test('only a real switch is counted', async () => {
  const { user, store } = fixture();
  assert.equal(await user.enabled(), true);
  await user.setEnabled(true);
  await user.setEnabled(false);
  await user.setEnabled(false);
  await user.setEnabled(true);
  const count = await counters(store);
  assert.deepEqual([count.turnedOn, count.turnedOff], [1, 1]);
  await assert.rejects(user.setEnabled('yes'), { code: 'input' });
});

test('drop removes the notes of conversations and saves even with none', async () => {
  const store = countingStore();
  const { user } = fixture({ store, script: [adds('Reads poetry')] });
  await user.learn({ message: 'I read poetry', from: 'c1' });
  store.saves = 0;
  assert.deepEqual(await user.drop([]), { changes: [] });
  assert.equal(store.saves, 0);
  assert.deepEqual(await user.drop(['c2']), { changes: [] });
  assert.equal(store.saves, 1);
  await assert.rejects(user.drop('c1'), { code: 'input' });
});

test('undo of nothing does not touch the store', async () => {
  const store = { ...memoryStore(), load: () => assert.fail('not needed') };
  const { user } = fixture({ store });
  assert.deepEqual(await user.undo([]), { undone: [], refused: [] });
  await assert.rejects(user.undo(['1']), { code: 'input' });
});

test('an undo that undoes nothing saves nothing', async () => {
  const { user, store } = fixture();
  assert.deepEqual(await user.undo([7]), { undone: [], refused: [{ n: 7, reason: 'gone' }] });
  assert.equal(await store.load('reader'), null);
});

test('a change by hand is tried three times and then throws', async () => {
  const store = memoryStore();
  const { user } = fixture({ store });
  await user.setEnabled(true);
  let saves = 0;
  store.save = async () => {
    saves += 1;
    return false;
  };
  await assert.rejects(user.notes.add('Loves westerns'), { code: 'conflict' });
  assert.equal(saves, 3);
  await assert.rejects(user.setEnabled(false), { code: 'conflict' });
});

test('a change by hand starts again from what someone else wrote', async () => {
  const store = memoryStore();
  const { user } = fixture({ store });
  const other = fixture({ store }).user;
  await Promise.all([user.notes.add('Reads poetry'), other.notes.add('Watches films')]);
  assert.equal((await user.notes.list()).length, 2);
});

test('statistics never break an operation', async () => {
  const store = { ...memoryStore(), count: async () => Promise.reject(new Error('down')) };
  assert.equal((await fixture({ store }).user.notes.add('Reads poetry')).changes.length, 1);
  const hanging = { ...memoryStore(), count: () => new Promise(() => {}) };
  const jobs = [];
  const { user } = fixture({ store: hanging, waitUntil: job => jobs.push(job) });
  assert.equal((await user.recall({ message: 'x' })).error, null);
  assert.equal(jobs.length, 1);
});

test('forget removes the record and the counters', async () => {
  const { user, store } = fixture();
  await user.notes.add('Reads poetry');
  await user.forget();
  assert.equal(await store.load('reader'), null);
  assert.deepEqual(await counters(store), {});
});

test('the store in memory keeps revisions and says what is due', async () => {
  const store = memoryStore();
  assert.equal(await store.save('a', '{}', null, START + 2), true);
  assert.equal(await store.save('a', '{}', null, null), false);
  await store.save('b', '{}', null, START + 1);
  await store.save('c', '{}', null, null);
  assert.deepEqual(await store.due(START + 2, 5), ['b', 'a']);
  assert.deepEqual(await store.due(START + 2, 1), ['b']);
  const { rev } = await store.load('a');
  await store.forget('a');
  await store.save('a', '{}', null, null);
  assert.equal(await store.save('a', '{}', rev, null), false);
});

test('the scripted model answers in order, throws and records requests', async () => {
  const model = scriptedModel(['one', new Error('down'), { text: 'two', tokensIn: 3 }]);
  assert.equal((await model({ system: 's', user: 'u' })).text, 'one');
  await assert.rejects(model({}), { message: 'down' });
  assert.equal((await model({})).tokensIn, 3);
  assert.match((await model({})).text, /"changes":\[\]/);
  assert.equal(model.requests.length, 4);
  const answering = scriptedModel(request => request.user.toUpperCase());
  assert.equal((await answering({ user: 'кино' })).text, 'КИНО');
});
