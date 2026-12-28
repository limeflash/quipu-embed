// Nothing comes back after `forget`: docs/DESIGN.md, "Forget". Over the real core, with one memory
// and with two over one store, as in two processes.
import assert from 'node:assert/strict';
import test from 'node:test';
import { createCore } from './core.js';
import { START, counters, fixture, realCore, saved } from './fixture.js';
import { memoryStore } from './testing.js';

const wasm = await realCore();
const imports = wasm && (await createCore(wasm).call({ do: 'import', notes: [] })).ok;
const options = { skip: wasm ? false : 'build the Rust core first' };

const LEARNED = JSON.stringify({
  said: [], changes: [{ do: 'add', text: 'Любит вестерны', quote: 'люблю вестерны' }],
});
const NOTHING = { changes: [], refused: [], asked: null, error: null };

/**
 * The person as the process sees them where the work is done, and as the one sees them where
 * everything is forgotten. `at` runs something once at a moment of the work: `model` while the
 * model thinks, `first` before the first save, `note` before the first save over a revision.
 */
function scene(processes) {
  const store = memoryStore();
  let moment = null;
  let action = null;
  const reach = async name => {
    if (name === moment) {
      moment = null;
      await action();
    }
  };
  const watched = {
    ...store,
    async save(...record) {
      await reach('first');
      if (record[2] !== null) {
        await reach('note');
      }
      return store.save(...record);
    },
  };
  const model = async ({ user }) => {
    await reach('model');
    const sorting = !user.includes('люблю');
    // Only the work under test costs something.
    const tokensIn = user.includes('заметка') ? 0 : 5;
    return { text: sorting ? '{"group":""}' : LEARNED, tokensIn, tokensOut: 0 };
  };
  const here = fixture({ core: undefined, wasm, store: watched, model }).user;
  const other = fixture({ core: undefined, wasm, store }).user;
  return {
    store,
    here,
    there: processes === 1 ? here : other,
    at(name, run) {
      moment = name;
      action = run;
    },
    reached: () => moment === null,
    texts: async () => ((await saved(store))?.notes ?? []).map(note => note.text),
  };
}

const works = {
  learn: user => user.learn({ message: 'Я люблю вестерны', from: 'c1' }),
  add: user => user.notes.add('Держит кота'),
  ...(imports && { import: user => user.notes.import([{ text: 'Читает стихи' }]) }),
};

/** An empty result of `learn`, the error `stale` of the others. */
async function endsWithNothing(name, running) {
  if (name === 'learn') {
    assert.deepEqual(await running, NOTHING);
  } else {
    await assert.rejects(running, { code: 'stale' });
  }
}

for (const processes of [1, 2]) {
  for (const [name, work] of Object.entries(works)) {
    for (const known of [false, true]) {
      for (const anew of [false, true]) {
        for (const moment of name === 'import' ? ['note'] : ['model', 'note']) {
          const title = `${name}, ${known ? 'a' : 'no'} record, forget at "${moment}"${
            anew ? ' and a new record' : ''}, ${processes} memory`;
          test(title, options, async () => {
            const { store, here, there, at, reached, texts } = scene(processes);
            if (known) {
              await here.notes.add('Старая заметка');
            }
            at(moment, async () => {
              await there.forget();
              if (anew) {
                await there.notes.add('Новая заметка');
              }
            });
            await endsWithNothing(name, work(here));
            assert.ok(reached());
            assert.deepEqual(await texts(), anew ? ['Новая заметка'] : []);
            assert.equal(await store.load('reader') === null, !anew);
            const { edited, ...rest } = await counters(store);
            assert.equal(edited, anew ? 1 : undefined);
            assert.ok(!rest.learns && !rest.tokensIn, 'the work counted nothing');
          });
        }
      }
    }
  }
}

const changes = {
  clear: user => user.notes.clear(),
  drop: user => user.drop(['c1']),
  switch: user => user.setEnabled(false),
  'switch and clear': user => user.setEnabled(false, { clear: true }),
  edit: user => user.notes.edit(1, 'Держит двух котов'),
  remove: user => user.notes.remove(1),
  undo: user => user.undo([1]),
};

for (const processes of [1, 2]) {
  for (const [name, change] of Object.entries(changes)) {
    test(`${name} does not go on in the record made after forget, ${processes} memory`, options, async () => {
      for (const anew of [false, true]) {
        const { here, there, at, reached, store, texts } = scene(processes);
        await here.notes.add('Держит кота');
        at('note', async () => {
          await there.forget();
          if (anew) {
            await there.notes.add('Новая заметка');
          }
        });
        await assert.rejects(change(here), { code: 'stale' });
        assert.ok(reached());
        assert.deepEqual(await texts(), anew ? ['Новая заметка'] : []);
        assert.equal((await saved(store))?.on ?? true, true);
      }
    });
  }
}

test('forget before the very first save: closed in one memory, open between two', options, async () => {
  for (const [name, work] of Object.entries(works)) {
    const one = scene(1);
    one.at('first', () => one.there.forget());
    await endsWithNothing(name, work(one.here));
    assert.deepEqual(await one.texts(), [], name);
    assert.deepEqual(await counters(one.store), {});

    // Nothing was there and nothing was left: the other process cannot know. "What remains".
    const two = scene(2);
    two.at('first', () => two.there.forget());
    await work(two.here);
    assert.equal((await two.texts()).length, 1, name);
  }
});

test('a record that came and went before the first save is not begun again', options, async () => {
  for (const [name, work] of Object.entries(works)) {
    const store = memoryStore();
    const other = fixture({ core: undefined, wasm, store }).user;
    let once = true;
    const watched = {
      ...store,
      async save(...record) {
        if (!once) {
          return store.save(...record);
        }
        once = false;
        await other.notes.add('С другого устройства');
        const done = await store.save(...record);
        await other.forget();
        return done;
      },
    };
    const model = async () => ({ text: LEARNED });
    const { user } = fixture({ core: undefined, wasm, store: watched, model });
    if (name === 'learn') {
      assert.equal((await work(user)).error, 'conflict');
    } else {
      await assert.rejects(work(user), { code: 'conflict' });
    }
    assert.equal(await store.load('reader'), null, name);
  }
});

test('forget before the first read ends every call that writes', options, async () => {
  const store = memoryStore();
  let during = null;
  const slow = {
    ...store,
    async load(name) {
      const run = during;
      during = null;
      await run?.();
      return store.load(name);
    },
  };
  const model = async () => ({ text: LEARNED });
  const { user } = fixture({ core: undefined, wasm, store: slow, model });
  for (const [name, work] of Object.entries({ ...works, ...changes })) {
    await user.setEnabled(true);
    during = () => user.forget();
    await endsWithNothing(name, work(user));
    assert.equal(await store.load('reader'), null, name);
  }
});

test('a record begun by the core or an earlier wrapper is known from one made after forget', options, async () => {
  const old = '{"v":1,"on":true,"epoch":1,"next":1,"nextChange":1,"notes":[],"log":[],"forgotten":[]}';
  for (const [name, work] of Object.entries(works)) {
    const { store, here, there, at, texts } = scene(2);
    await store.save('reader', old, null, null);
    at('note', async () => {
      await there.forget();
      await there.notes.add('Новая заметка');
    });
    await endsWithNothing(name, work(here));
    assert.deepEqual(await texts(), ['Новая заметка']);
  }
});

test('what another device writes is merged, not taken for a forget', options, async () => {
  for (const known of [false, true]) {
    for (const moment of ['first', 'note']) {
      for (const work of Object.values(works)) {
        const { here, there, at, texts } = scene(2);
        if (known) {
          await here.notes.add('Старая заметка');
        }
        at(moment, () => there.notes.add('С другого устройства'));
        await work(here);
        assert.equal((await texts()).length, known ? 3 : 2);
      }
    }
  }
});

test('an edit and an import merge with a drop, a switch and a clear', options, async () => {
  for (const change of [changes.drop, changes.switch]) {
    const { here, there, at, texts } = scene(2);
    await here.notes.add('Держит кота');
    at('note', () => change(there));
    await changes.edit(here);
    assert.deepEqual(await texts(), ['Держит двух котов']);
  }
  if (imports) {
    const { here, there, at, texts } = scene(2);
    await here.notes.add('Держит кота');
    at('note', () => there.notes.clear());
    await works.import(here);
    assert.deepEqual(await texts(), ['Читает стихи']);
  }
});

test('a note sent to the model is not written after a clear, a drop or a switch', options, async () => {
  for (const processes of [1, 2]) {
    for (const known of [false, true]) {
      for (const change of [changes.clear, changes.drop, changes.switch]) {
        const { store, here, there, at, texts } = scene(processes);
        if (known) {
          await here.setEnabled(true);
        }
        at('model', () => change(there));
        await assert.rejects(works.add(here), { code: 'stale' });
        assert.deepEqual(await texts(), []);
        // The person is still there, and the model was paid for.
        assert.equal((await counters(store)).tokensIn, 5);
      }
    }
  }
});

test('two first messages at once are both kept', options, async () => {
  const { store, here, there, texts } = scene(2);
  const both = await Promise.all([works.add(here), there.notes.add('Ходит в горы')]);
  assert.deepEqual(both.map(({ changes: [made] }) => made.do), ['add', 'add']);
  assert.deepEqual((await texts()).sort(), ['Держит кота', 'Ходит в горы']);
  assert.ok((await saved(store)).epoch >= 2 ** 32);
});

test('each record begins a life of its own', options, async () => {
  const { store, here } = scene(1);
  const lives = new Set();
  for (let round = 0; round < 20; round += 1) {
    await here.setEnabled(true);
    lives.add((await saved(store)).epoch);
    await here.forget();
  }
  assert.equal(lives.size, 20);
  assert.ok([...lives].every(life => Number.isSafeInteger(life) && life > 2 ** 32));
});

test('a forget that fails is an error, and what ran has stopped', options, async () => {
  const store = memoryStore();
  let user;
  const model = async () => {
    await assert.rejects(user.forget(), { code: 'store' });
    return { text: LEARNED };
  };
  const down = { ...store, forget: async () => { throw new Error('down'); } };
  ({ user } = fixture({ core: undefined, wasm, store: down, model }));
  assert.deepEqual(await works.learn(user), NOTHING);
  assert.deepEqual((await saved(store)).notes, []);
});

test('a recall that began before forget counts nothing and cleans nothing', options, async () => {
  const store = memoryStore();
  let during = async () => {};
  const slow = {
    ...store,
    async load(name) {
      const record = await store.load(name);
      await during();
      return record;
    },
  };
  const { user, clock } = fixture({ core: undefined, wasm, store: slow });
  await user.notes.add('Держит кота');
  clock.time = START + 3 * 86_400_000;
  during = async () => {
    during = async () => {};
    await user.forget();
  };
  assert.match((await user.recall({ message: 'Кто у меня живёт?' })).block, /кота/);
  assert.equal(await store.load('reader'), null);
  assert.deepEqual(await counters(store), {});
});

test('a purge that meets a forget cleans nothing and has not failed', options, async () => {
  const store = memoryStore();
  let during = null;
  const watched = {
    ...store,
    async save(...record) {
      const run = during;
      during = null;
      await run?.();
      return store.save(...record);
    },
  };
  const { memory, user, clock } = fixture({ core: undefined, wasm, store: watched });
  await user.notes.add('Держит кота');
  clock.time = START + 3 * 86_400_000;
  during = () => user.forget();
  assert.deepEqual(await memory.purge(), { cleaned: 0, failed: 0, more: false });
  assert.equal(await store.load('reader'), null);
});

test('the tokens of a note count when it cannot be saved', options, async () => {
  const store = memoryStore();
  const model = async () => ({ text: '{"group":""}', tokensIn: 5, tokensOut: 2 });
  const { user } = fixture({ core: undefined, wasm, store, model });
  await user.setEnabled(true);
  store.save = async () => { throw new Error('down'); };
  await assert.rejects(user.notes.add('Держит кота'), { code: 'store' });
  const { tokensIn, tokensOut, edited } = await counters(store);
  assert.deepEqual([tokensIn, tokensOut, edited], [5, 2, undefined]);
});
