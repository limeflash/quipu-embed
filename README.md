# quipu-embed

Memory for the assistant inside your app or site.

A person says "no horror, please" on Monday. On Friday the assistant already knows. The person can see every note,
undo it, change it or switch memory off.

> **Early version.** The API will change without notice until 1.0.

- **Your data stays yours.** Notes live in your database, the model is called with your key. The module has no server.
- **Notes, not a blob.** Every note is separate, has the words it came from, and can be undone.
- **Checked by code.** The model only proposes. A note without a real quote from the person's message is refused; so is
  anything that looks like a password.
- **Statistics without text.** Ready numbers for the person and for the owner of the app.
- **Small.** One WebAssembly file and a thin wrapper, no dependencies.

## Use

```js
import { createMemory } from "quipu-embed";
import wasm from "quipu-embed/quipu_embed.wasm";

const memory = createMemory({ wasm, store, model, rules, timeZone: "Europe/Berlin" });
const mine = memory.forUser(userId);

// Before the answer: what the assistant should know.
const { block } = await mine.recall({ message });

// Beside the answer: what is worth remembering.
const { changes } = await mine.learn({ message, before, from: conversationId });

// "Undo" under the answer.
await mine.undo(changes.map(change => change.n));
```

`store` is a few functions over your database, `model` is one function that calls your model. To try it with no key and
no database, build the core and run the example:

```sh
cargo build --release --target wasm32-unknown-unknown
node js/example.mjs
```

There is no package yet: build the `.wasm` from source and put it beside the files in `js/`.

How it works and why: [docs/DESIGN.md](docs/DESIGN.md). It grew out of [Quipu](https://github.com/limeflash/quipu),
memory for coding agents.

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your choice.
