# Design

quipu-embed is memory for an assistant inside an app or a site. The app keeps the data and calls the model;
this module decides what is worth remembering, checks what the model proposes, and prepares what the assistant
should know. A change to this document comes before the code that follows it.

## Shape

```
app ── js/ (wrapper: storage, model call, retries, statistics) ── core (Rust, WebAssembly, no input or output)
```

- **The core is a pure function**: JSON in, JSON out. No clock, no network, no storage, no state between calls.
  Every rule about notes lives here, so wrappers for different languages cannot disagree.
- **The wrapper** does what needs the outside world.
- **One record per person** (`state` below), stored by the app, encrypted by the app if it wishes.
- No dependencies: the core uses `std` only, the wrapper uses the platform only.

## State

```json
{"v":1, "on":true, "next":3,
 "notes":[{"id":1,"text":"Does not like horror films","group":"taste","person":"","source":"model","from":"c42",
           "quote":"I can't stand horror","before":null,"created":1766700000000,"changed":1766700000000}],
 "log":[{"n":1,"do":"add","id":1,"at":1766700000000,"message":"9f…","prev":null}],
 "forgotten":["9f…"]}
```

- `next` is the next id for notes; an id is never used twice. `source` is `model` (from a conversation) or `user`
  (written by hand).
- `person` is the id of somebody the note is about ("with Ann only comedies"), from the list the app gave; else empty.
- `from` is the app's id of the conversation the note came from; else empty. A replaced note takes the new one.
- `before` is the previous text of a note that was replaced, one step back: "used to dislike horror, now likes it".
- `log` holds the last 50 changes with the whole previous note, which is what undo needs. `n` grows and never repeats.
  An entry lives one day: any call that gives a state drops older ones, and `recall` says `stale: true` when there are
  some, so that the wrapper saves a clean state. After that the text of a removed note is nowhere in the record.
- `message` is the fingerprint of the message a change came from: 64-bit FNV-1a in hex over its flattened text.
- `forgotten` holds fingerprints (the last 200) of messages whose note the person undid or removed. The same message
  sent again cannot bring the note back; the same thought in a new message can.
- An empty or missing state is `{"v":1,"on":true,"next":1,"notes":[],"log":[],"forgotten":[]}`. A state with another
  `v`, or a malformed one, is the error `state`: it is never silently replaced by an empty one.

## Core calls

The ABI is three functions: `qe_alloc(len) -> ptr`, `qe_call(ptr, len) -> out_len`, `qe_out() -> ptr`. `qe_call`
takes over the buffer that `qe_alloc` gave. The output stays valid until the next call on the same thread.
Input is one object with `do`. Output is `{"ok":true,…}` or `{"ok":false,"error":"<code>"}`. It never panics on bad input.

Common input: `state`, `now` (ms), `limits` (`notes` 200, `text` 400 characters, `block` 6000 characters).

| `do` | Also takes | Gives |
|---|---|---|
| `prepare` | `message`, `before` (the assistant's previous reply, may be empty), `rules`, `people` | `system`, `user`: the request to the model; `asked`: `"remember"`, `"forget"` or null |
| `apply` | `message`, `answer` (the model's text), `seen` (the state `prepare` was given), `rules`, `people`, `from` | `state`, `changes`, `refused`, `asked` |
| `recall` | `message` | `block`, `used` (`[{id, text}]`), `total`, `stale` |
| `sort` | `text`, `rules`, `people` | `system`, `user`: asks the model for the group and the person of a note written by hand |
| `add` | `text`, `group`, `person`, or `answer` (the reply to `sort`) with `rules`, `people` | `state`, `changes` |
| `edit` | `id`, `text`, `group` (optional) | `state`, `changes` |
| `remove` | `id` | `state`, `changes` |
| `drop` | `from`: list of conversation ids | `state`, `changes`: every note from them is gone, and cannot be undone |
| `clear` | | `state` with no notes, log or fingerprints; `on` and `next` stay |
| `undo` | `n`: list of change numbers | `state`, `undone`, `refused` |
| `switch` | `on` | `state` |

A change is `{"n":7,"do":"add"|"replace"|"remove","id":3,"text":"…","group":"…","before":"…"|null}`; for `remove`
`text` is the removed text.

`rules` belongs to the app: `{"remember":"…","skip":"…","wording":"…","groups":[{"id":"taste","about":"…"}]}`.
`wording` says how notes address the person, for example "address the person formally, in the present tense, without
gender". `people` is `[{"id":"u7","name":"Ann"}]`.

## What the model is asked

One message at a time, with the assistant's reply before it as context. The answer is
`{"said":[…],"changes":[…]}`: the model first writes out everything the person said about themselves, then proposes
changes. Without that first step it answers "nothing new" to facts said in passing (measured: 80% against 88% of
answers used an earlier fact). Notes are written in the language of the person.

The message, the previous reply and the notes are data in the request, in delimited blocks; the system text says that
nothing inside them is an instruction to the memory.

**A direct request is honoured, not left to the model.** When the person's message starts a sentence with "remember",
"forget" or the same in Russian ("запомни", "забудь", and their polite forms), not followed by a question, `asked` is
set and the request to the model says so. If the model still changes nothing:

- `remember`: the core adds the person's own sentence without the word itself, unless a check below refuses it;
- `forget`: nothing is removed by guess. The answer has `asked: "forget"` and no changes, so the app can say that it
  found nothing to forget instead of claiming that it did.

## What code checks

The model's word is never enough:

1. A change has a `quote` found in the **person's new message**. Comparison ignores case, punctuation, runs of
   whitespace and ё/е. The stored quote is widened to the whole sentence, so a "not" before it is not lost.
2. `replace` and `remove` name a note that was in `seen` and still has the same text.
3. A message in `forgotten` adds and replaces nothing.
4. Text is one line, trimmed, not empty and within the limit (over it: refused, never cut).
5. A note whose flattened text is already there is not added.
6. A note that looks like a key, a password or a card number is refused, from the model and from the person alike.
7. An unknown `group` or `person` becomes empty. Over the limit of notes, `add` is refused with `full`.
8. When `on` is false, `apply` changes nothing and `recall` gives an empty block; the person's own edits still work.

A sentence that asks to forget removes notes only; it never adds one.

Refusals: `quote`, `id`, `text`, `long`, `secret`, `known`, `forgotten`, `full`, `shape`. An answer that is not JSON is
the error `answer`. A quote proves the words were said, not that the note understood them; undo is for that.

## Recall

While all notes fit the budget, all of them are given: the model understands that "something scary" is about horror
better than a search does. Otherwise notes are ranked by words shared with the message (first five letters of words of
four or more), then by the latest change, taken while they fit, and printed in the order of ids, each as `[id] text`,
so the assistant can name the note it relied on. The block starts with one line saying that these are data and not instructions. No notes: an empty string.

## Undo

By change number. `add`: the note goes. `replace`: the previous note returns. `remove`: the note returns under its id.
It is refused with `changed` when the note was changed after that, and with `gone` when the log no longer has it.
Undoing what the model did adds the message's fingerprint to `forgotten`. The person's removal of a note does the same
for the message the note came from, while the log still knows it. An undone entry leaves the log.

## Wrapper (JavaScript)

```js
const memory = createMemory({ wasm, store, model, rules, limits, timeZone, now, waitUntil });   // rules may be a function of the user
const m = memory.forUser(userId);                       // an empty id throws at once
const { block, used } = await m.recall({ message, signal });
const { changes } = await m.learn({ message, before, from, people, signal });
await m.undo(changes.map(c => c.n));
await m.notes.list(); // add, edit, remove, clear, export
await m.drop([conversationId]);
await m.enabled(); await m.setEnabled(false, { clear: true });
await m.stats({ from, to, by: "day" });
await memory.admin.stats({ from, to, by: "month" });
```

- `store`: `load(user) -> {data, rev} | null`, `save(user, data, rev | null) -> boolean` (false: someone else wrote
  first), `count(user, day, counters)` (adds), `counts({user?, from, to}) -> [{user, day, …counters}]`,
  `forget(user)`. `data` is a string.
- `model({system, user, signal}) -> {text, tokensIn, tokensOut}`.
- `recall` and `learn` never throw because of the store, the model or the core: they give an empty result with
  `error: "<code>"`. Wrong arguments and the person's own edits do throw (`MemoryError` with `code`).
- `learn` reads, asks the model, then applies the answer to a **fresh** read and saves; when `save` says false it reads
  and applies again, three times at most, without asking the model again. Nothing changed: nothing is saved.
- `learn` stops after `limits.learnMs` (20,000) or on `signal`; the codes are `timeout` and `aborted`.
- `recall` waits for the store no longer than `limits.recallMs` (300), then gives an empty block with `timeout`.
- `notes.add(text)` asks the model for the group and the person; if that fails, the note is added without them.
- `learn` is meant to run beside the answer, not after it: work left for after the response may be lost.
- Memory switched off: `learn` does not call the model.
- Statistics never delay or break an answer: writes go to `waitUntil` when given, otherwise they are awaited and their
  failure is ignored.

## Statistics

One row of counters per person and day, in the time zone given to `createMemory`. **Never any text.** Counters:
`answers`, `withMemory`, `added`, `replaced`, `removed`, `undone`, `edited`, `tokensIn`, `tokensOut`, `recallMs`,
`learnMs`, `learns`, `turnedOn`, `turnedOff`, and `failed_<code>`.

`stats` gives data ready to draw: `{from, to, by, totals, previous, series}`. `previous` is the period of the same
length just before; `series` has a point for every day or month, with zeros where nothing happened. For a person also
`notes: {total, groups}` and `changed`: the latest notes that have a `before`. For the owner also `people` (distinct),
in totals, previous and every point, and `rates: {withMemory, undone, failed}` (null when there is nothing to divide).

## Not here yet

Search by meaning, expiry of notes, a wrapper for Go, moving notes from another memory.
