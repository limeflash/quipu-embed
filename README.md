# quipu-embed

Memory for the assistant inside your app or site.

A person says "no horror, please" on Monday. On Friday the assistant already knows. The person can see every note,
undo it, change it or switch memory off.

https://github.com/user-attachments/assets/c8203018-7214-4085-b3e2-57fa9ed777c0

The film, 80 seconds: [English](https://github.com/limeflash/quipu-embed/releases/download/v0.2.0/quipu-embed-en.mp4), [Russian](https://github.com/limeflash/quipu-embed/releases/download/v0.2.0/quipu-embed-ru.mp4).

> **Early version.** The API may change until 1.0; [CHANGELOG.md](CHANGELOG.md) says what changed.

- **Your data stays yours.** Notes live in your database, the model is called with your key. The module has no server.
- **Notes, not a blob.** Every note is separate, has the words it came from, and can be undone.
- **Checked by code.** The model only proposes. A note without a real quote from the person's message is refused; so is
  anything that looks like a password.
- **Statistics without text.** Ready numbers for the person and for the owner of the app.
- **Small.** One WebAssembly file and a thin wrapper for JavaScript, with no dependencies, or for Go, with one.
  A program in Rust links the core itself.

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

`store` is a few functions over your database, `model` is one function that calls your model. Give every save a new random
revision: one used twice can bring notes back after `forget`. To try it with no key and
no database, build the core and run the example:

```sh
cargo build --release --target wasm32-unknown-unknown
node js/example.mjs
```

There is no npm package yet. Take `quipu_embed.wasm` from a [release](https://github.com/limeflash/quipu-embed/releases), which
also has its SHA-256, and put it beside the files of `js/` from the same tag.

## Use from Go

```go
import quipuembed "github.com/limeflash/quipu-embed/go"

memory, err := quipuembed.New(quipuembed.Options{Wasm: wasm, Store: store, Model: model, Rules: rules})
mine, err := memory.ForUser(userID)

// Before the answer: what the assistant should know. It never fails the answer; the reason is in recalled.Err.
recalled := mine.Recall(ctx, message)

// Beside the answer: what is worth remembering.
learned := mine.Learn(ctx, quipuembed.LearnInput{Message: message, Before: before, From: conversationID})

// "Undo" under the answer.
result, err := mine.Undo(ctx, numbers)
```

`Store` is an interface of six methods over your database, `Model` one function. The program stays a single static file
without cgo: the core runs in [wazero](https://github.com/tetratelabs/wazero), the only dependency. It needs Go 1.25.

Take the package, and `quipu_embed.wasm` from the [release](https://github.com/limeflash/quipu-embed/releases/tag/v0.4.0) of
the same version to embed into your program:

```sh
go get github.com/limeflash/quipu-embed/go@v0.4.0
```

To try it with no key and no database, build the core as above and run `go run ./example` in `go/`.
The package `embedtest` has a store in memory and a scripted model for your own tests.

## Use from Rust

```toml
[dependencies]
quipu-embed = { git = "https://github.com/limeflash/quipu-embed", tag = "v0.4.0" }
```

```rust
let memory = Memory::new(store, Options { rules, ..Options::default() });
let mine = memory.user("me")?;

// Before the answer: what the assistant should know. It never fails the answer; the reason is in `error`.
let recalled = mine.recall(&message);

// Beside the answer, on a thread or a task of your own: what is worth remembering.
if let Prepared::Ask(learning) = mine.prepare_learn(LearnInput { message, before, from, people }) {
    let reply = ask_model(learning.request()); // your own call: system, user, schema
    let learned = learning.apply(reply);
}

// "Undo" under the answer.
let result = mine.undo(&numbers)?;
```

The core is linked in: no WebAssembly, no dependencies, no async runtime. `Store` is a trait of six methods;
[docs/DESIGN.md](docs/DESIGN.md#store) has the statements for SQLite. It needs Rust 1.100.

- To cancel a learn, drop `learning`: nothing is written. Set your own limit of time on the model.
- Give `Options::background`, or every `recall` writes to the store before it returns.
- Call `memory.purge(0)` on a background thread when the app starts, and once a day.
- With `panic = "abort"` a defect of the core would end your app instead of being an error. The tests run it that way too.

To try it with no key and no database: `cargo run --example assistant`. The module `testing` has a store in memory, a
scripted model and `check_store`, a check of your own `Store`.

## Learn only from what the person writes to the assistant

In every language: never give `learn` a transcript of a call or a meeting, an email or a document. Other people speak there, and
their words would become notes about this person.

## Bring the notes you already have

From version 0.3.0, up to 200 notes of one person move in with one call, without the model:

```js
const { results } = await mine.notes.import([{ text: "Watches with subtitles", group: "habit", created: 1735689600000 }]);
// Go: results, err := mine.Notes.Import(ctx, notes, quipuembed.ImportOptions{})
```

Every note gets its answer: an id, or the reason it was refused. The call may be repeated when its answer was lost. What
a repeat does, and when it can bring a note back, is in [docs/DESIGN.md](docs/DESIGN.md#import).

## Update the core, and go back

The core (`.wasm`) can be replaced apart from your program. It says what it is:

```js
const { version, contract, reads, writes } = await memory.version(); // Go: memory.Version(ctx)
```

- A core that does not fit the wrapper is the error `contract`. No note is given, changed or sent to the model by then.
- A core may take over, or come back, when its `reads` has every record format saved so far: the `writes` of each core
  that was in use.
- A record that is newer than the core is the error `newer`. Leave it as it is and take a core that fits.

The full promise is in [docs/DESIGN.md](docs/DESIGN.md#the-promise), what changed is in [CHANGELOG.md](CHANGELOG.md).

How it works and why: [docs/DESIGN.md](docs/DESIGN.md). It grew out of [Quipu](https://github.com/limeflash/quipu),
memory for coding agents.

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your choice.
