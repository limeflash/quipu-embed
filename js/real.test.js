// The wrapper over the real core. Build it first:
// cargo build --release --target wasm32-unknown-unknown
import assert from 'node:assert/strict';
import test from 'node:test';
import { DAY, counters, fixture, realCore, saved } from './fixture.js';
import { memoryStore } from './testing.js';

const wasm = await realCore();
const options = { skip: wasm ? false : 'build the Rust core first' };

const rules = { groups: [{ id: 'taste', about: 'films and books' }], fallback: 'taste' };

/** A memory over the real core. */
const real = more => fixture({ core: undefined, wasm, rules, ...more });

const answer = change => JSON.stringify({ said: [], changes: [change] });

const dislike = answer({
  do: 'add', text: 'Не любит фильмы ужасов', group: 'taste', quote: 'я не люблю ужасы',
});

test('learn, recall and undo', options, async () => {
  const { user, store } = real({ script: [dislike, dislike] });
  const message = 'Кстати, я не люблю ужасы.';
  const learned = await user.learn({ message, from: 'c1' });
  assert.equal(learned.error, null);
  assert.deepEqual(learned.changes.map(change => [change.do, change.by]), [['add', 'model']]);
  const recalled = await user.recall({ message: 'Что-нибудь страшное?' });
  assert.deepEqual(recalled.used.map(note => note.text), ['Не любит фильмы ужасов']);
  const { undone } = await user.undo(learned.changes.map(change => change.n));
  assert.deepEqual(undone.map(change => change.by), ['model']);
  assert.deepEqual(await user.notes.list(), []);
  const again = await user.learn({ message });
  assert.deepEqual(again.refused.map(refusal => refusal.reason), ['forgotten']);
  const count = await counters(store);
  assert.deepEqual([count.added, count.undone], [1, 1]);
});

test('the model gets the schema of its reply', options, async () => {
  const { user, memory, model } = real();
  await user.learn({ message: 'Кстати, я не люблю ужасы.' });
  await user.notes.add('Любит вестерны');
  const { version } = await memory.version();
  const older = version === null || /^0\.[0-3]\./.test(version);
  for (const [at, first] of [[0, 'said'], [1, 'group']]) {
    const { schema } = model.requests[at];
    if (older) {
      assert.equal(schema, undefined);
    } else {
      assert.equal(Object.keys(JSON.parse(schema).properties)[0], first);
    }
  }
});

test('notes by hand, the fallback group and refusals', options, async () => {
  const { user, model } = real();
  const { changes } = await user.notes.add('Любит вестерны');
  assert.deepEqual([changes[0].group, changes[0].by], ['taste', 'user']);
  await user.notes.edit(changes[0].id, 'Любит старые вестерны');
  // An edit by hand is a correction: nothing is remembered as `before`.
  const [edited] = await user.notes.list();
  assert.deepEqual([edited.text, edited.before], ['Любит старые вестерны', null]);
  // Notes written by hand have no conversation, and an empty id drops nothing.
  assert.deepEqual(await user.drop(['']), { changes: [] });
  assert.equal((await user.notes.list()).length, 1);
  const asked = model.requests.length;
  await assert.rejects(user.notes.add('пароль qwerty123'), { code: 'secret' });
  assert.equal(model.requests.length, asked);
  await user.notes.remove(changes[0].id);
  assert.deepEqual(await user.notes.list(), []);
});

const named = Boolean(process.env.QUIPU_EMBED_WASM);
const cuts = { skip: options.skip || (named && 'an earlier core uses all of it') };

test('of the reply before, the model gets the last 2000 characters', cuts, async () => {
  const { user, model } = real();
  const end = `${'ё'.repeat(1980)} Включить детектив?`.slice(-1999);
  await user.learn({ message: 'Да', before: `Начало.${'🎬'.repeat(5000)}${end}` });
  assert.ok(model.requests[0].user.includes(`<assistant>\n🎬${end}\n</assistant>`));
});

test('a removed note written by hand again is back', options, async () => {
  const { user } = real();
  const { changes } = await user.notes.add('Любит вестерны');
  await user.notes.remove(changes[0].id);
  await user.notes.add('Любит вестерны');
  assert.deepEqual((await user.notes.list()).map(note => note.id), [2]);
});

test('what began before a clear is not written', options, async () => {
  let clear;
  const script = async () => {
    await clear();
    return dislike;
  };
  const { user, store } = real({ script });
  clear = () => user.notes.clear();
  const result = await user.learn({ message: 'Я не люблю ужасы.' });
  assert.deepEqual(result.refused.map(refusal => refusal.reason), ['stale']);
  assert.deepEqual((await saved(store)).notes, []);
});

test('a direct request is known without a model', options, async () => {
  const { memory } = real();
  assert.equal(await memory.asks('Запомни: сервер стоит в кладовке.'), 'remember');
  assert.equal(await memory.asks('Do you remember that film?'), null);
});

test('old log entries go after a day', options, async () => {
  const store = memoryStore();
  const { memory, user, clock } = real({ store });
  await user.notes.add('Читает стихи');
  await memory.forUser('other').notes.add('Has a home server');
  assert.deepEqual(await store.due(clock.time, 5), []);
  clock.time += 2 * DAY;
  await user.recall({ message: 'Книги' });
  assert.deepEqual((await saved(store)).log, []);
  assert.deepEqual(await memory.purge(), { cleaned: 1, failed: 0, more: false });
  assert.deepEqual((await saved(store, 'other')).log, []);
});

test('a record of another version is an error', options, async () => {
  const store = memoryStore();
  await store.save('reader', '{"v":2}', null, null);
  const { user, memory } = real({ store });
  const code = (await memory.version()).contract === 0 ? 'state' : 'newer';
  assert.equal((await user.recall({ message: 'Кино' })).error, code);
  await assert.rejects(user.notes.add('A new note'), { code });
  assert.equal((await store.load('reader')).data, '{"v":2}');
});
