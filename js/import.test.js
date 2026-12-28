// Notes the app already has, moved in with `notes.import`.
import assert from 'node:assert/strict';
import test from 'node:test';
import { createCore } from './core.js';
import { DAY, START, counters, fixture, gate, realCore, saved } from './fixture.js';
import { memoryStore } from './testing.js';

const wasm = await realCore();

/** A core from before the call refuses even an import of nothing. */
async function takesImports() {
  const reply = wasm && await createCore(wasm).call({ do: 'import', notes: [] });
  return reply?.ok === true;
}

// Only an earlier core, named by scripts/compat.sh, may lack the call: the one built here must not.
const older = Boolean(process.env.QUIPU_EMBED_WASM) && !await takesImports();
const built = { skip: wasm ? false : 'build the Rust core first' };
const options = { skip: built.skip || (older && 'the core under test has no import') };

const rules = { groups: [{ id: 'taste', about: 'films and books' }], fallback: 'taste' };

/** A memory over the real core. */
const real = more => fixture({ core: undefined, wasm, rules, ...more });

/** The notes of these texts, as the app gives them. */
const notes = (...texts) => texts.map(text => ({ text }));

/** A store that counts what it was asked to do. */
function watched(store = memoryStore()) {
  const watching = { ...store, loads: 0, saves: 0, counts_written: 0 };
  watching.load = user => {
    watching.loads += 1;
    return store.load(user);
  };
  watching.save = (...record) => {
    watching.saves += 1;
    return store.save(...record);
  };
  watching.count = (...row) => {
    watching.counts_written += 1;
    return store.count(...row);
  };
  return watching;
}

/** The text and the date of every note. */
const dated = async user => (await user.notes.list()).map(note => [note.text, note.created]);

test('each note is taken or refused by itself, in one load and one save', options, async () => {
  const store = watched();
  const { user, model } = real({ store });
  await user.setEnabled(true);
  Object.assign(store, { loads: 0, saves: 0, counts_written: 0 });
  const list = [
    { text: 'Не любит фильмы ужасов', group: 'taste', person: 'u7', created: 1000 },
    { text: 'пароль qwerty123' },
    'не объект',
    { text: 'Держит сервер в кладовке', group: 'nowhere', person: 'u9' },
    { text: 'не любит фильмы УЖАСОВ!' },
    { text: ' ' },
    null,
  ];
  const { results } = await user.notes.import(list, { people: [{ id: 'u7', name: 'Ann' }] });
  assert.deepEqual(results, [
    { id: 1, reason: null },
    { id: null, reason: 'secret' },
    { id: null, reason: 'shape' },
    { id: 2, reason: null },
    { id: 1, reason: 'known' },
    { id: null, reason: 'text' },
    { id: null, reason: 'shape' },
  ]);
  assert.deepEqual([store.loads, store.saves, store.counts_written], [1, 1, 0]);
  assert.equal(model.requests.length, 0);
  const found = (await saved(store)).notes;
  assert.deepEqual(
    found.map(note => [note.id, note.text, note.group, note.person, note.source, note.created]),
    [
      [1, 'Не любит фильмы ужасов', 'taste', 'u7', 'user', 1000],
      [2, 'Держит сервер в кладовке', 'taste', '', 'user', START],
    ],
  );
  assert.deepEqual((await saved(store)).log, []);
});

test('a date that JSON would lose is still refused', options, async () => {
  const { user } = real();
  const list = [
    { text: 'без даты' },
    { text: 'ноль', created: 0 },
    { text: 'давно', created: 5 },
    { text: 'потом', created: START + DAY },
    { text: 'не число', created: NaN },
    { text: 'без конца', created: Infinity },
    { text: 'без начала', created: -Infinity },
    { text: 'до 1970', created: -1 },
    { text: 'дробь', created: 1.5 },
    { text: 'словами', created: '2020-01-01' },
    { text: 'не дата', created: new Date(NaN) },
    { text: 'большое', created: 5n },
    { text: 'знак', created: Symbol('x') },
    { text: 'круг', created: list => list },
  ];
  const { results } = await user.notes.import(list);
  assert.deepEqual(results.map(result => result.reason), [
    null, null, null, null, 'date', 'date', 'date', 'date', 'date', 'date', 'date', 'date',
    'date', 'date',
  ]);
  assert.deepEqual(await dated(user), [
    ['без даты', START], ['ноль', START], ['давно', 5], ['потом', START],
  ]);
  // The list of the app is as it was.
  assert.ok(Number.isNaN(list[4].created));
  assert.equal(list[5].created, Infinity);
});

test('what JSON cannot write refuses its note and no other', options, async () => {
  const { user } = real();
  const circle = {};
  circle.text = circle;
  const { results } = await user.notes.import([
    5n, circle, { text: 'Кино', group: 5n }, { text: 'Кино', person: circle }, { text: 'Кот', circle },
  ]);
  assert.deepEqual(results.map(result => result.reason), ['shape', 'shape', 'shape', 'shape', null]);
});

test('nothing is saved when nothing is taken, and an empty list reads nothing', options, async () => {
  const store = watched();
  const { user } = real({ store });
  assert.deepEqual(await user.notes.import([]), { results: [] });
  assert.equal(store.loads, 0);
  const { results } = await user.notes.import(notes('', 'password 1234'));
  assert.deepEqual(results.map(result => result.reason), ['text', 'secret']);
  // A record is begun before the core is asked, and no more than that.
  assert.deepEqual([store.loads, store.saves, store.counts_written], [2, 1, 0]);
  assert.deepEqual((await saved(store)).notes, []);
  await user.notes.import(notes('', 'password 1234'));
  assert.deepEqual([store.loads, store.saves, store.counts_written], [4, 1, 0]);
});

test('a list that is none, or too long, takes nothing', options, async () => {
  const store = watched();
  const { user } = real({ store });
  for (const wrong of [undefined, null, 'Кино', { text: 'Кино' }]) {
    await assert.rejects(user.notes.import(wrong), { code: 'input' });
  }
  await assert.rejects(user.notes.import(notes('Кино'), { people: 'Ann' }), { code: 'input' });
  const long = notes(...Array.from({ length: 201 }, (_, number) => `Заметка ${number}`));
  await assert.rejects(user.notes.import(long), { code: 'input' });
  assert.deepEqual((await saved(store)).notes, []);
  assert.equal((await user.notes.import(long.slice(0, 200))).results.length, 200);
});

test('memory switched off takes an import and stays off', options, async () => {
  const { user } = real();
  await user.setEnabled(false);
  const { results } = await user.notes.import(notes('Читает стихи'));
  assert.deepEqual(results, [{ id: 1, reason: null }]);
  assert.equal(await user.enabled(), false);
});

test('a repeat after a lost answer makes no second copy', options, async () => {
  const inner = memoryStore();
  let lost = false;
  const store = {
    ...inner,
    async save(...record) {
      const done = await inner.save(...record);
      if (lost) {
        lost = false;
        throw new Error('the connection broke');
      }
      return done;
    },
  };
  const { user } = real({ store });
  const list = notes('Читает стихи', 'Держит кота');
  await user.setEnabled(true);
  lost = true;
  await assert.rejects(user.notes.import(list), { code: 'store' });
  const { results } = await user.notes.import(list);
  assert.deepEqual(results, [{ id: 1, reason: 'known' }, { id: 2, reason: 'known' }]);
  assert.equal((await user.notes.list()).length, 2);
});

test('a repeat after an edit and a removal', options, async () => {
  const { user } = real();
  const list = notes('Читает стихи', 'Держит кота');
  await user.notes.import(list);
  await user.notes.edit(1, 'Читает книги');
  const { changes } = await user.notes.remove(2);
  const { results } = await user.notes.import(list);
  assert.deepEqual(results, [{ id: 1, reason: 'known' }, { id: null, reason: 'forgotten' }]);
  await user.undo(changes.map(change => change.n));
  assert.deepEqual((await user.notes.import(list)).results, [
    { id: 1, reason: 'known' }, { id: 2, reason: 'known' },
  ]);
});

test('a conflict on the first save is tried again on a fresh read', options, async () => {
  const inner = memoryStore();
  const other = real({ store: inner });
  let first = true;
  const store = watched({
    ...inner,
    async save(...record) {
      if (first) {
        first = false;
        await other.user.notes.add('Ходит в горы');
      }
      return inner.save(...record);
    },
  });
  const { user } = real({ store });
  const { results } = await user.notes.import(notes('Читает стихи'));
  assert.deepEqual(results, [{ id: 2, reason: null }]);
  // The refused save was to begin the record: the import goes on with the one that is there.
  assert.deepEqual([store.loads, store.saves], [3, 2]);
  assert.deepEqual((await dated(user)).map(([text]) => text), ['Ходит в горы', 'Читает стихи']);
});

test('an import beside a learn that waits for the model loses neither', options, async () => {
  const asked = gate();
  const answer = gate();
  const script = async () => {
    asked.open();
    await answer.promise;
    const change = { do: 'add', text: 'Любит кино', quote: 'люблю кино' };
    return JSON.stringify({ said: [], changes: [change] });
  };
  const { user } = real({ script });
  const learning = user.learn({ message: 'Я люблю кино' });
  await asked.promise;
  await user.notes.import(notes('Читает стихи'));
  answer.open();
  const learned = await learning;
  assert.deepEqual([learned.error, learned.changes.length], [null, 1]);
  assert.deepEqual((await dated(user)).map(([text]) => text), ['Читает стихи', 'Любит кино']);
});

test('nothing is written over a newer record', options, async () => {
  const store = watched();
  const data = '{"v":2,"mood":"бодрое"}';
  await store.save('reader', data, null, null);
  const { user, memory } = real({ store });
  const code = (await memory.version()).contract === 0 ? 'state' : 'newer';
  await assert.rejects(user.notes.import(notes('Читает стихи')), { code });
  assert.equal(store.saves, 1);
  assert.equal((await store.load('reader')).data, data);
});

/** The core under test as one from before the call: itself when it is that old. */
function beforeImport() {
  const core = createCore(wasm);
  if (older) {
    return core;
  }
  return {
    call: request => (request.do === 'import' ? { ok: false, error: 'input' } : core.call(request)),
  };
}

test('a core too old for the call says so, and nothing is changed', built, async () => {
  const store = watched();
  const { user } = real({ store, core: beforeImport() });
  await assert.rejects(user.notes.import(notes('Читает стихи')), { code: 'unsupported' });
  assert.deepEqual((await saved(store)).notes, []);
  await user.notes.add('Держит кота');
  const before = await store.load('reader');
  await assert.rejects(user.notes.import(notes('Читает стихи')), {
    code: 'unsupported', message: /too old for this call; no note was changed/,
  });
  assert.deepEqual(await store.load('reader'), before);
  assert.deepEqual([store.saves, (await counters(store)).edited], [2, 1]);
});
