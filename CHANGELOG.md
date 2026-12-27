# Changelog

One number for the core and both wrappers. What a core and a wrapper promise each other is in
[docs/DESIGN.md](docs/DESIGN.md#versions). Every release says which contract it has and which record format it writes.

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
