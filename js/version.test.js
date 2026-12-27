// What the core is, whether it fits, and records it is too old for.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { fakeCore } from './fake-core.js';
import { START, counters, fixture, realCore } from './fixture.js';
import { memoryStore, scriptedModel } from './testing.js';

const wasm = await realCore();
const options = { skip: wasm ? false : 'build the Rust core first' };
const real = more => fixture({ core: undefined, wasm, ...more });

const BEFORE_VERSIONS = { version: null, contract: 0, reads: [1], writes: 1 };

/** The stand-in core with these replies to the call for its version, the last one for ever. */
function versioned(...replies) {
  const inner = fakeCore();
  const core = {
    asked: 0,
    call(request) {
      if (request.do !== 'version') {
        return inner.call(request);
      }
      core.asked += 1;
      return replies.length > 1 ? replies.shift() : replies[0];
    },
  };
  return core;
}

/** Everything that reads the notes of a person or changes them. */
const operations = user => ({
  list: () => user.notes.list(),
  export: () => user.notes.export(),
  add: () => user.notes.add('Любит кино'),
  import: () => user.notes.import([{ text: 'Любит кино' }]),
  edit: () => user.notes.edit(1, 'Любит кино'),
  remove: () => user.notes.remove(1),
  clear: () => user.notes.clear(),
  undo: () => user.undo([1]),
  drop: () => user.drop(['c1']),
  enabled: () => user.enabled(),
  'switch off': () => user.setEnabled(false),
  'switch off and clear': () => user.setEnabled(false, { clear: true }),
  stats: () => user.stats({ from: '2026-05-10', to: '2026-05-10' }),
});

/** Each of them fails with this code, and the record stays as it was. */
async function untouched({ user, store, model }, code) {
  const before = await store.load('reader');
  assert.equal((await user.recall({ message: 'Кино' })).error, code);
  assert.equal((await user.learn({ message: 'Кино' })).error, code);
  for (const [name, operation] of Object.entries(operations(user))) {
    await assert.rejects(operation(), { code }, name);
  }
  assert.deepEqual(await store.load('reader'), before);
  assert.equal(model.requests.length, 0);
  assert.equal((await counters(store))[`failed_${code}`], 2);
}

test('the version of the real core is that of the package', options, async () => {
  const { memory } = real();
  const found = await memory.version();
  const { version } = JSON.parse(await readFile(new URL('./package.json', import.meta.url), 'utf8'));
  const expected = { version, contract: 1, reads: [1], writes: 1 };
  // Only scripts/compat.sh names another core, an earlier one with its own version or none; the
  // one built here must say what it is.
  const named = Boolean(process.env.QUIPU_EMBED_WASM);
  if (named && found.contract === 0) {
    assert.deepEqual(found, BEFORE_VERSIONS);
    return;
  }
  assert.deepEqual(found, named ? { ...expected, version: found.version } : expected);
});

test('the core is asked once, and again after a failure', async () => {
  const right = { ok: true, version: '1.2.3', contract: 1, reads: [1, 2], writes: 2 };
  const core = versioned({ ok: true }, right);
  const { memory, user } = fixture({ core });
  await assert.rejects(memory.version(), { code: 'core' });
  const [first, second] = await Promise.all([
    memory.version(), memory.version(), user.notes.add('Читает стихи'), user.recall({ message: 'Книги' }),
  ]);
  assert.equal(core.asked, 2);
  assert.deepEqual(first, { version: '1.2.3', contract: 1, reads: [1, 2], writes: 2 });
  // The app may do what it likes with its copy.
  first.reads.push(9);
  assert.deepEqual([second.reads, (await memory.version()).reads], [[1, 2], [1, 2]]);
});

test('a core from before the call still works', async () => {
  const { memory, user } = fixture({ core: versioned({ ok: false, error: 'input' }) });
  assert.deepEqual(await memory.version(), BEFORE_VERSIONS);
  await user.notes.add('Читает стихи');
  assert.equal((await user.recall({ message: 'Книги' })).total, 1);
});

test('a core that does not fit is refused before anything is done', async () => {
  const store = memoryStore();
  await fixture({ store }).user.notes.add('Читает стихи');
  const { data, rev } = await store.load('reader');
  await store.save('reader', data, rev, START);
  // Another contract may bring any other fields.
  const made = fixture({ store, core: versioned({ ok: true, version: '9.0.0', contract: 7, reads: 'all' }) });
  await untouched(made, 'contract');
  await assert.rejects(made.memory.version(), {
    code: 'contract', message: /the core 9\.0\.0 has contract 7, this wrapper takes 0 to 1/,
  });
  // One error, and not a failure of every record.
  await assert.rejects(made.memory.purge(), { code: 'contract' });
});

test('a reply that is not a version is the error core', async () => {
  const right = { ok: true, version: '1.0.0', contract: 1, reads: [1], writes: 1 };
  for (const wrong of [
    null, {}, { ok: false, error: 'state' }, { ...right, contract: 0 }, { ...right, contract: '1' },
    { ...right, contract: 1.5 }, { ...right, version: '' }, { ...right, reads: [] },
    { ...right, reads: [null] }, { ...right, writes: null },
  ]) {
    const { memory } = fixture({ core: versioned(wrong) });
    await assert.rejects(memory.version(), { code: 'core' }, JSON.stringify(wrong));
  }
});

test('nothing is written over a newer record', options, async () => {
  const made = real();
  await made.user.notes.add('Читает стихи');
  await made.user.notes.edit(1, 'Читает книги');
  const { data } = await made.store.load('reader');
  const old = (await made.memory.version()).contract === 0;
  const changes = [state => Object.assign(state, { v: 2 })];
  // The cores before 0.2.0 drop an unknown field: the reason why format 1 gets no new one.
  if (!old) {
    const mood = { mood: 'бодрое' };
    changes.push(
      state => Object.assign(state, mood),
      state => Object.assign(state.notes[0], mood),
      state => Object.assign(state.log[0], mood),
      state => Object.assign(state.log[1].prev, mood),
    );
  }
  for (const change of changes) {
    const state = JSON.parse(data);
    change(state);
    const store = memoryStore();
    await store.save('reader', JSON.stringify(state), null, START);
    const newer = real({ store, model: scriptedModel() });
    await untouched(newer, old ? 'state' : 'newer');
    assert.deepEqual(await newer.memory.purge(), { cleaned: 0, failed: 1, more: false });
    assert.equal((await store.load('reader')).data, JSON.stringify(state));
  }
});

test('a record that becomes newer on the way is left as it is', options, async () => {
  const data = '{"v":2,"mood":"бодрое"}';
  const store = memoryStore();
  const takeOver = async () => store.save('reader', data, (await store.load('reader'))?.rev ?? null, null);

  // While the model is thinking.
  const answer = '{"changes":[{"do":"add","text":"Любит кино","quote":"люблю кино"}]}';
  const model = async () => {
    await takeOver();
    return { text: answer };
  };
  const learning = real({ store, model });
  const code = (await learning.memory.version()).contract === 0 ? 'state' : 'newer';
  assert.equal((await learning.user.learn({ message: 'Я люблю кино' })).error, code);
  assert.equal((await store.load('reader')).data, data);

  // Between the read and the save: the second attempt sees it.
  await store.forget('reader');
  let saves = 0;
  const raced = {
    ...store,
    async save(...record) {
      saves += 1;
      await takeOver();
      return store.save(...record);
    },
  };
  await assert.rejects(real({ store: raced }).user.setEnabled(false), { code });
  assert.equal(saves, 1);
  assert.equal((await store.load('reader')).data, data);
});
