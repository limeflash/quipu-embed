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

How it works and why: [docs/DESIGN.md](docs/DESIGN.md). It grew out of [Quipu](https://github.com/limeflash/quipu),
memory for coding agents.

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your choice.
