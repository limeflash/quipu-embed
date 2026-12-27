// Records of the previous release read by the core of now, and the other way round. Run by
// scripts/compat.sh, which builds the previous core.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { createCore } from './core.js';

const previousPath = process.env.QUIPU_EMBED_PREVIOUS_WASM;
const currentPath = new URL('../target/wasm32-unknown-unknown/release/quipu_embed.wasm', import.meta.url);
const options = { skip: previousPath ? false : 'run scripts/compat.sh' };

const NOW = 1_767_000_000_000;
const common = {
  rules: { groups: [{ id: 'taste', about: 'films' }, { id: 'home', about: 'things' }], fallback: 'taste' },
  people: [{ id: 'u7', name: 'Ann' }],
};

const change = (...changes) => JSON.stringify({ said: [], changes });

/** One of every way to change a record, so that every field of it is filled in at some step. */
const STEPS = [
  {
    do: 'apply', from: 'c1', message: 'С Ann я смотрю комедии. Ещё у меня сервер в кладовке.',
    answer: change(
      { do: 'add', text: 'Смотрит комедии с Ann', group: 'taste', person: 'u7', quote: 'смотрю комедии' },
      { do: 'add', text: 'Держит сервер в "кладовке" \\ 🏠', group: 'home', quote: 'сервер в кладовке' },
    ),
  },
  { do: 'add', text: 'Читает стихи' },
  {
    do: 'apply', from: 'c2', message: 'Теперь с Ann только драмы.',
    answer: change({ do: 'replace', id: 1, text: 'С Ann смотрит драмы', quote: 'только драмы' }),
  },
  {
    do: 'apply', from: 'c3', message: 'Стихи я больше не читаю.',
    answer: change({ do: 'remove', id: 3, quote: 'больше не читаю' }),
  },
  { do: 'undo', n: [5] },
  { do: 'edit', id: 3, text: 'Читает стихи по вечерам', group: 'home' },
  { do: 'edit', id: 1, text: 'С Ann смотрит старые драмы' },
  { do: 'remove', id: 2 },
  { do: 'switch', on: false },
  { do: 'switch', on: true },
  { do: 'drop', from: ['c2'] },
  { do: 'clear' },
];

const load = async path => createCore(await readFile(path));

async function ask(core, request) {
  const reply = await core.call({ now: NOW, ...common, ...request });
  assert.equal(reply.ok, true, `${request.do}: ${JSON.stringify(reply)}`);
  return reply;
}

/** What a core from before 0.3.0 cannot do, but must read. */
const IMPORT = {
  do: 'import',
  notes: [{ text: 'Любит джаз', group: 'taste', person: 'u7', created: NOW - 1_000_000 }],
};

/** The record after every step, as this core writes it. */
async function recordsOf(core) {
  const replies = [];
  let state = null;
  const imports = (await core.call({ do: 'import', notes: [] })).ok;
  // Last before `clear`, so that the ids and numbers in the other steps stay.
  const steps = imports ? STEPS.toSpliced(-1, 0, IMPORT) : STEPS;
  for (const [index, step] of steps.entries()) {
    const now = NOW + index;
    const reply = await ask(core, { ...step, state, seen: state, now });
    assert.deepEqual(reply.refused ?? [], [], step.do);
    ({ state } = reply);
    replies.push({ step: `${index}: ${step.do}`, now, state, purgeAt: reply.purgeAt });
  }
  return replies;
}

async function formatsOf(core) {
  const reply = await core.call({ do: 'version' });
  return reply.ok ? reply : { reads: [1], writes: 1 };
}

async function compare(writer, reader) {
  const { writes } = await formatsOf(writer);
  assert.ok((await formatsOf(reader)).reads.includes(writes), `format ${writes} is read`);
  for (const { step, now, state, purgeAt } of await recordsOf(writer)) {
    // The text and not only the values: nothing is added, lost or moved.
    const read = await ask(reader, { do: 'prune', state, now });
    assert.equal(JSON.stringify(read.state), JSON.stringify(state), step);
    assert.deepEqual([read.changed, read.purgeAt], [false, purgeAt], step);

    const recalled = await ask(reader, { do: 'recall', message: 'Кино', state, now });
    const texts = state.on ? state.notes.map(note => note.text) : [];
    assert.deepEqual(recalled.used.map(note => note.text), texts, step);

    // The next change keeps all there was, and the writer reads what it gives.
    const added = await ask(reader, { do: 'add', text: 'Любит вестерны', state, now });
    assert.deepEqual(added.state.notes.slice(0, -1), state.notes, step);
    assert.deepEqual(added.state.log.slice(0, -1), state.log, step);
    assert.deepEqual(added.state.forgotten, state.forgotten, step);
    const back = await ask(writer, { do: 'prune', state: added.state, now });
    assert.equal(JSON.stringify(back.state), JSON.stringify(added.state), step);
  }
}

test('the steps fill every field of a record', options, async () => {
  const records = (await recordsOf(await load(previousPath))).map(({ state }) => state);
  const notes = records.flatMap(state => state.notes);
  for (const field of ['person', 'group', 'from', 'quote', 'before', 'beforeFrom', 'message']) {
    assert.ok(notes.some(note => note[field]), field);
  }
  assert.ok(records.some(state => state.forgotten.length > 0));
  assert.ok(records.some(state => !state.on));
  const log = records.flatMap(state => state.log);
  assert.deepEqual([...new Set(log.map(entry => entry.do))].sort(), ['add', 'remove', 'replace']);
  assert.ok(log.some(entry => entry.prev?.beforeFrom));
  // And the core of now writes imported notes for the other to read.
  const now = (await recordsOf(await load(currentPath))).flatMap(({ state }) => state.notes);
  assert.ok(now.some(note => note.source === 'user' && note.message));
});

test('the core of now reads what the previous one wrote', options, async () => {
  await compare(await load(previousPath), await load(currentPath));
});

test('the previous core reads what the core of now writes', options, async () => {
  await compare(await load(currentPath), await load(previousPath));
});
