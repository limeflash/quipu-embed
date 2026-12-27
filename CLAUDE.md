# quipu-embed: project rules

Read [docs/DESIGN.md](docs/DESIGN.md) first. A change to it comes before the code that follows it.

- **No dependencies.** The core is Rust 1.100 with `std` only; the JavaScript wrapper is plain
  JavaScript with types in `.d.ts`. The Go wrapper has one, wazero, and what wazero itself needs.
- **Rules about notes live in the core**, never in a wrapper.
- **The core never panics** on any input and never reads a clock, a file or the network.
- **Quality claims are measured numbers.** A change to the text sent to the model is measured before it is merged.
- **This repository is public.** No personal names, paths, emails, names of private projects or real conversations in
  code, tests, docs or commit messages.
- Docs and comments in English. Tests include text in other languages, Cyrillic at least.
- Checks: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `node --test "js/*.test.js"`, `npx -p typescript@5.9 tsc -p js`;
  in `go/`, after building the `.wasm`: `gofmt -l .`, `go vet ./...`, `go test ./...` (CI adds `-race`), `go mod tidy -diff`.
