// Recall, learn, undo and statistics with a scripted model: no key and no network.
import { readFile } from 'node:fs/promises';
import { createMemory } from './index.js';
import { memoryStore, scriptedModel } from './testing.js';

const path = new URL('../target/wasm32-unknown-unknown/release/quipu_embed.wasm', import.meta.url);

/** The real core when it is built, else the small stand-in of the tests. */
async function chooseCore() {
  try {
    return { wasm: await readFile(path) };
  } catch (error) {
    if (error.code !== 'ENOENT') {
      throw error;
    }
    console.log('The core is not built, a stand-in is used:');
    console.log('cargo build --release --target wasm32-unknown-unknown');
    const { fakeCore } = await import('./fake-core.js');
    return { core: fakeCore() };
  }
}

const answer = JSON.stringify({
  said: ['не любит ужасы'],
  changes: [{ do: 'add', text: 'Не любит фильмы ужасов', quote: 'ужасы я не люблю' }],
});

const memory = createMemory({
  ...await chooseCore(),
  store: memoryStore(),
  model: scriptedModel([answer]),
});
const reader = memory.forUser('reader');
const message = 'Посоветуй кино на вечер, только ужасы я не люблю.';

console.log('recall', await reader.recall({ message }));
const learned = await reader.learn({ message, from: 'conversation-1' });
console.log('learn', learned);
console.log('recall', await reader.recall({ message: 'А что почитать?' }));
console.log('undo', await reader.undo(learned.changes.map(change => change.n)));

const today = new Date().toISOString().slice(0, 10);
const { totals, notes } = await reader.stats({ from: today, to: today });
console.log('statistics', { totals, notes });
