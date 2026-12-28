# Changelog

One number for the core and the wrappers. What a core and a wrapper promise each other is in
[docs/DESIGN.md](docs/DESIGN.md#versions). Every release says which contract it has and which record format it writes.

## 0.4.0

Contract 1. Reads and writes record format 1, as before.

- **A native API for programs in Rust**, for example a desktop app: `Memory` over a `Store` of the app, with types instead of
  JSON and without WebAssembly. `learn` takes two steps, and the app calls its model between them as it likes. The module
  `testing` has a store in memory, a scripted model and `check_store`, which checks the app's own store. Rust 1.100 or later, no
  dependencies. docs/DESIGN.md, "Native API (Rust)".
- Measured with three small local models, in Russian and English, with the schema and without. Of these take Gemma 4 E4B, and
  set `limits.block` to 1500. Nothing in the code changed for it. docs/DESIGN.md, "Local models".
- **JavaScript and Go: nothing comes back after `forget`.** Until now a note could be written again by work that began
  before it: a `learn` or a note that waited for the model, an import, also a change that met a `forget` and then a new
  record. Now it writes nothing, in another process over the same store too. One gap remains between processes: a `forget` for a person who has no
  record, in the milliseconds before the work saves its first, empty one. All processes must have the new wrapper.
  docs/DESIGN.md, "Forget". What an app may notice:
  - The first `learn`, note or import of a person saves an empty record before anything else, so people from whom nothing was
    learned have one too, and `export` gives it instead of null.
  - Changes by hand can fail with `stale`: everything was forgotten after the call began. `notes.add` that asks the model also
    does so after a `clear`, a `drop` or a switch of memory; until now it wrote the note after them.
  - The store must never use a revision twice, also not for a record made again. This was written down for Go only.
  - No new method of the store, no new record format; the text for the model is the same.
- JavaScript and Go: the tokens of a note written by hand count also when the note could not be saved.
- The app's model also gets `schema`, a JSON schema of the reply: in JavaScript `model({system, user, schema, signal})`, in Go
  `ModelRequest.Schema`. llama-server and APIs with structured output can hold a model to it. An app that does not look
  at it notices nothing, and the text for the model is the same. In the core it is the argument `"schema":true` of
  `prepare` and `sort`; with an earlier core there is no schema. docs/DESIGN.md, "The schema of the reply".
- The C functions of the `.wasm` moved to a package of their own, `quipu-embed-wasm` in `wasm/`. The command that builds
  the core, the name of the file and its place are the same. A program in Rust that depends on `quipu-embed` no longer
  builds a dynamic library beside it. Whoever built a native library with `qe_call` finds it under the same name.

## 0.3.1

Contract 1. Reads and writes record format 1, as before.

- Go: a call of the core is stopped after five seconds, an import after five minutes, and gives the error `core`; nothing is
  saved. `Close` stops what still runs after five seconds. Until now a core that looped for ever
  would have stopped the whole program, not one call. No core was seen to do that.
- Go: every call of the core is slower for it. Three to seven times: a `Recall` over 200 notes took 19 ms instead of 4, over
  200 of the longest notes 94 ms instead of 17. Its limit is 300 ms as before: an app with many long notes on a slow
  server may need to raise `Limits.Recall`.
- The core and the JavaScript wrapper only have the new version number. It is built into the `.wasm`, whose SHA-256 is
  another one for that reason alone. An app may keep the core of 0.3.0 with this wrapper.

## 0.3.0

Contract 1. Reads and writes record format 1, as before.

- Notes an app already has can be imported with their own dates, up to 200 in one call: the call `import`, in JavaScript
  `notes.import(list)`, in Go `Notes.Import(ctx, list, options)`. It may be repeated: docs/DESIGN.md, "Import".
- New reason of a refusal: `date`. New error: `unsupported`, when the core is older than 0.3.0 and has no import.
- No new counter.
- Of the assistant's previous reply (`before`) the core uses the last 2000 characters. It used to send all of it to the
  model. An app that cuts the reply itself need not.
- The description of `NoModel` in Go says that adding a removed note again brings it back.

## 0.2.0

Contract 1. Reads and writes record format 1, as before.

- The core tells its version, its contract and its record formats: the call `version`, in JavaScript `memory.version()`,
  in Go `memory.Version(ctx)`.
- A wrapper refuses a core that does not fit it with the new error `contract`. Cores from before this release fit: their
  contract is 0 and their version is unknown.
- A record that is newer than the core is the new error `newer`: a higher `v`, or a field the core does not know. Until now a
  higher `v` was `state`, and an unknown field was lost in silence at the next save. `state` now means damaged.
- `purge` fails with `contract` when the core does not fit, instead of counting every record as failed.
- Releases have the built `.wasm` with its SHA-256.

## 0.1.0

Never released. The files said this number up to the commit `21e09cd1`, which apps build from.
