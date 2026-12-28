# Design

quipu-embed is memory for an assistant inside an app or a site. The app keeps the data and calls the model;
this module decides what is worth remembering, checks what the model proposes, and prepares what the assistant
should know. A change to this document comes before the code that follows it.

## Shape

```
app ── js/ or go/ (wrapper: storage, model call, retries, statistics) ── core (Rust, WebAssembly, no input or output)
```

- **The core is a pure function**: JSON in, JSON out. No clock, no network, no storage, no state between calls.
  Every rule about notes lives here, so wrappers for different languages cannot disagree.
- **The wrapper** does what needs the outside world.
- **One record per person** (`state` below), stored by the app, encrypted by the app if it wishes.
- No dependencies: the core uses `std` only, the JavaScript wrapper uses the platform only. The Go wrapper has one,
  explained in its section.

## State

```json
{"v":1, "on":true, "epoch":1, "next":3, "nextChange":2,
 "notes":[{"id":1,"text":"Does not like horror films","group":"taste","person":"","source":"model","from":"c42",
           "quote":"I can't stand horror","before":null,"beforeFrom":"","message":"9f…",
           "created":1766700000000,"changed":1766700000000}],
 "log":[{"n":1,"do":"add","id":1,"at":1766700000000,"message":"9f…","prev":null}],
 "forgotten":["9f…"]}
```

- `next` is the next id for notes; an id is never used twice. `source` is `model` (from a conversation) or `user`
  (written by hand).
- `person` is the id of somebody the note is about ("with Ann only comedies"), from the list the app gave; else empty.
- `from` is the app's id of the conversation the note came from; else empty. A replaced note takes the new one.
- `before` is the previous text of a note that the **model** replaced, one step back: "used to dislike horror, now likes
  it"; `beforeFrom` is the conversation that text came from. An edit by hand is a correction and sets neither.
- `epoch` grows with every `clear`, `drop` and `switch`. What was learned from a state of another epoch is not written:
  deleting and switching off always win over a `learn` that began earlier. The core begins a record at 1; the wrappers
  for JavaScript and Go begin it at a random number, which tells a record made again from the one before: see Forget.
- `log` holds the last 50 changes with the whole previous note, which is what undo needs. `n` comes from
  `nextChange`, grows and never repeats, also after `clear`.
  An entry lives one day: any call that gives a state drops older ones, and `recall` says `stale: true` when there are
  some, so that the wrapper saves a clean state. After that the text of a removed note is nowhere in the record.
  Every call that gives a state also gives `purgeAt`: when its oldest entry is due (ms), or null. The app stores it in
  the open beside the record, so records that nobody opens again are found and cleaned on a schedule.
- `message` is the fingerprint of the message a change came from: 64-bit FNV-1a in hex over its flattened text. The text
  of an imported note counts as the message it came from, so of all notes with the source `user` only imported ones have one.
- `forgotten` holds fingerprints (the last 200) of messages whose note the person undid or removed. The same message
  sent again cannot bring the note back; the same thought in a new message can.
- An empty or missing state is `{"v":1,"on":true,"epoch":1,"next":1,"nextChange":1,"notes":[],"log":[],"forgotten":[]}`.
  A damaged state is the error `state`, one that is newer than the core is `newer`: neither is ever silently replaced by an empty one or
  written over. What is newer is said in Versions below.

## Core calls

The ABI is three functions: `qe_alloc(len) -> ptr`, `qe_call(ptr, len) -> out_len`, `qe_out() -> ptr`. `qe_call`
takes over the buffer that `qe_alloc` gave. The output stays valid until the next call on the same thread.
Input is one object with `do`. Output is `{"ok":true,…}` or `{"ok":false,"error":"<code>"}`. It never panics on bad input.

Common input: `state`, `now` (ms), `limits` (`notes` 200, `text` 400 characters, `block` 6000 characters).

| `do` | Also takes | Gives |
|---|---|---|
| `prepare` | `message`, `before` (the assistant's previous reply, may be empty; its last 2000 characters count), `rules`, `people`, `schema` (optional) | `system`, `user`: the request to the model; `asked`: `"remember"`, `"forget"` or null; with `"schema":true` also `schema`, a JSON schema of the reply as text |
| `apply` | `message`, `answer` (the model's text), `seen` (the state `prepare` was given), `rules`, `people`, `from` | `state`, `changes`, `refused`, `asked` |
| `recall` | `message` | `block`, `used` (`[{id, text}]`), `total`, `stale` |
| `sort` | `text`, `rules`, `people`, `schema` (optional) | `system`, `user`, `schema` when asked for: asks the model for the group and the person of a note written by hand |
| `add` | `text`, `group`, `person`, or `answer` (the reply to `sort`) with `rules`, `people` | `state`, `changes` |
| `import` | `notes`: up to 200 of `{text, group, person, created}`, `rules`, `people` | `state`, `results`: see Import |
| `edit` | `id`, `text`, `group` (optional) | `state`, `changes` |
| `remove` | `id` | `state`, `changes` |
| `drop` | `from`: list of conversation ids | `state`, `changes`: every note from them is gone, every `before` from them too, and it cannot be undone. An empty id is ignored: notes written by hand have none |
| `clear` | | `state` with no notes, log or fingerprints; `on` and `next` stay, `epoch` grows |
| `undo` | `n`: list of change numbers | `state`, `undone`, `refused` |
| `switch` | `on` | `state` |
| `prune` | | `state` without old log entries, `changed` |
| `asks` | `message` | `asked`: `"remember"`, `"forget"` or null, without a model |
| `version` | nothing, not even the common input | `version`, `contract`, `reads`, `writes`: see Versions |

A change is `{"n":7,"do":"add"|"replace"|"remove","id":3,"text":"…","group":"…","before":"…"|null,"by":"model"|"user"}`;
for `remove` `text` is the removed text. `undone` is a list of the changes that were undone.

`rules` belongs to the app: `{"remember":"…","skip":"…","wording":"…","groups":[{"id":"taste","about":"…"}],"fallback":"taste"}`.
`wording` says how notes address the person, for example "address the person formally, in the present tense, without
gender". `people` is `[{"id":"u7","name":"Ann"}]`.

## What the model is asked

One message at a time, with the assistant's reply before it as context, and the notes there are. While all notes fit
`limits.block`, all of them are sent; otherwise those chosen as in Recall below, by the words of the message and of the
reply before it, so that a short "no, not any more" still finds the note it is about. Past that limit a request stops
growing with the memory. A note that was left out cannot be replaced from that message, and a repeat of it is caught only when the
text is the same.

Of the reply before it only the last 2000 characters are used, for choosing the notes and in the request. The core cuts
it, between characters, so an app gives the whole reply. The end stays, because a reply usually ends with the question
that a short "yes" or "no" answers. `message` is not cut. A core before 0.3.0 does not cut.

The number was measured on 20 made-up people with 240 messages, once for each row. The replies there are short, so
they were lengthened to about 8000 characters with other replies, and the real one ended 0, 750, 1500 or 3000
characters before the end. How many of 54 changed habits the memory had right at the end, and of 15 habits that a single
exception must not change:

| The model was given | Changes | Kept |
|---|---|---|
| the short reply as it was | 43 | 12 |
| the whole long text | 43 | 10 |
| its last 2000 characters | 46 | 11 |
| its last 1000 | 45 | 11 |
| its last 500 | 44 | 12 |
| no reply | 40 | 11 |

So 2000 is not clearly worse than the whole text. One run shows only large differences: the order of these rows means
nothing, and even the reply as such makes no clear difference here. It took 1808 calls of models, the judges' included. It
does not show how long real replies are or where in them the question stands, nor other models or languages than
Russian. A question more than 2000 characters before the end is lost. The smaller limits did not do worse here
either; 2000 is taken because it loses such a question least often.

The answer is
`{"said":[…],"changes":[…]}`: the model first writes out everything the person said about themselves, then proposes
changes. Without that first step it answers "nothing new" to facts said in passing (measured: 80% against 88% of
answers used an earlier fact). Notes are written in the language of the person.

The message, the previous reply, the notes and the names of people are data in the request, in delimited blocks, and
cannot close their block: `<` in them becomes `‹`. The system text says that nothing inside them is an instruction.
A name is chosen by another person, so it never stands in the system text.

**A direct request is honoured, not left to the model.** When the person's message starts a sentence with "remember",
"forget" or the same in Russian ("запомни", "забудь", and their polite forms), not followed by a question, `asked` is
set and the request to the model says so. If the model still changes nothing:

- `remember`: the core adds the person's own sentence without the word itself, unless a check below refuses it;
- `forget`: nothing is removed by guess. The answer has `asked: "forget"` and no changes, so the app can say that it
  found nothing to forget instead of claiming that it did.

## What code checks

The model's word is never enough:

1. A change has a `quote` found in the **person's new message**. Comparison ignores case, punctuation, runs of
   whitespace and ё/е. The stored quote is widened to the whole sentence, so a "not" before it is not lost, and cut to the
   length of a note.
2. `replace` and `remove` name a note that was in `seen` and still has the same text.
3. A message in `forgotten` adds and replaces nothing.
4. Text is made one line (runs of whitespace and control characters become one space), is not empty and is within the
   limit (over it: refused, never cut).
5. A note whose flattened text is already there is not added.
6. A note that looks like a key, a password or a card number is refused, from the model and from the person alike.
7. An unknown or missing `group` becomes `rules.fallback` (empty when there is none); an unknown `person` becomes empty.
   A `replace` that names no group or person keeps those of the note. Over the limit of notes, `add` is refused with `full`.
8. When `seen` has another `epoch` than the state, every change is refused with `stale`.
9. When `on` is false, `apply` changes nothing and `recall` gives an empty block; the person's own edits still work.

A sentence that asks to forget removes notes only: what the model adds or replaces from it is refused as `quote`. Other
sentences of the same message are not affected.

Refusals: `quote`, `id`, `text`, `long`, `secret`, `known`, `forgotten`, `full`, `shape`, `stale`, and in
`import` also `date`. An answer that is not JSON is
the error `answer`. `refused` is `[{index, reason}]`, by the place in the model's answer. `add`, `edit` and `sort` give the
reason as their error, so a password written by hand is not sent to the model either. A quote proves the words were said, not that the note understood them; undo is for that.

## Recall

While all notes fit the budget, all of them are given: the model understands that "something scary" is about horror
better than a search does. Otherwise notes are ranked by words shared with the message (first five letters of words of
four or more), then by the latest change, taken while they fit, and printed in the order of ids, each as `[id] text`,
so the assistant can name the note it relied on. The block starts with one line saying that these are data and not instructions. No notes: an empty string.

## Undo

By change number. `add`: the note goes. `replace`: the previous note returns. `remove`: the note returns under its id.
It is refused with `changed` when the note was changed after that, with `gone` when the log no longer has it, and with
`full` when there is no room for a removed note. `refused` is `[{n, reason}]`.
Undoing what the model did adds the message's fingerprint to `forgotten`. The person's removal of a note does the same
for the message the note came from, while the log still knows it. An undone entry leaves the log.

## Import

Notes an app already has move here in one call: at most 200 of one person, one load and one save, no model. For a
person without a record there is one more of each, to begin it: see Forget.

```js
const { results } = await m.notes.import([{ text, group, person, created }], { people });
// Go: results, err := m.Notes.Import(ctx, notes, quipuembed.ImportOptions{People: people})
```

`results` has one answer for each note, in the same order: `{"id":12,"reason":null}` for a note that was taken,
`{"id":null,"reason":"long"}` for a refused one. `known` also names the note that is there. The notes keep their
order. A refused note never stops the others; over the limit of notes the first ones are taken and the rest are
`full`. More than 200 notes, or a list that is no list, is the error `input`, and nothing is taken.

- **The checks are those of a note written by hand**: `text`, `long`, `secret`, `known`, `full`; an unknown group
  becomes `rules.fallback`, an unknown person becomes empty. An item that is not an object with a text is `shape`.
- **`created`** is in milliseconds since 1970, and becomes both `created` and `changed`: an old note does not pass for
  the latest. Missing, null or zero: the date is not known, and it is `now`. Later than `now`: `now`, or the note
  would stay the latest for ever. Anything else, a text, a fraction, a number below zero: the note is refused with
  `date`. A wrong date is not guessed at.
- **`source` is `user`**, with an empty `from` and `quote`: no conversation and no words prove such a note.
- **Nothing goes to the log**, like with `drop`: 200 entries would push out the changes the person may still want to
  undo. So an import cannot be undone as a whole; each note can be removed, and that can be undone. `epoch` stays.
- **Statistics count nothing**: it is neither the model nor the person. There is no new counter.
- **Memory switched off**: the import works, like every edit by hand, and does not switch memory on.
- **Beside a `learn`**: whoever saves second reads again. Neither loses what the other wrote. The model has not seen
  the notes that came meanwhile, so it may add the same fact in other words, as after a note written by hand.

**The call may be repeated**, for example when the answer was lost. A note that was taken before is refused and makes
no second copy:

| Since the first call the note was | A repeat |
|---|---|
| left as it was, or edited by hand | `known`, with its id |
| removed by hand, or at the person's request in a conversation | `forgotten` |
| replaced by the model | `forgotten` |
| removed or edited, and that was undone | `known`, with its id |

It is recognised by its flattened text. What does not hold:

- After `clear` or `forget` nothing is known of earlier notes, and a repeat brings them all back. An app that clears a
  memory must not repeat an import that began before.
- `forgotten` keeps the last 200 fingerprints. When 200 others came after it, the note can come back.
  They are also those of messages: a note with the very text of a message whose change was undone is `forgotten` too.
- A note whose text the app changed between the calls is another note.
- A note that was refused is judged anew. One refused as `known` because of a note the person wrote is taken when that
  note is gone by the time of the repeat.
- A core before 0.3.0 does not note that the model replaced or removed an imported note. If one was in use between the
  calls, such a note comes back.

A core before 0.3.0 does not know the call. The wrapper then gives the error `unsupported`, and no note is changed:
when the core answers `input`, the wrapper asks it for an import of no notes, and a core that refuses that too does
not know the call.

## Wrapper (JavaScript)

```js
const memory = createMemory({ wasm, store, model, rules, limits, timeZone, now, waitUntil });   // rules may be a function of the user
const m = memory.forUser(userId);                       // an empty id throws at once
const { block, used } = await m.recall({ message, signal });
const { changes } = await m.learn({ message, before, from, people, signal });
await m.undo(changes.map(c => c.n));
await m.notes.list(); // add, import, edit, remove, clear, export
await m.drop([conversationId]);
await m.enabled(); await m.setEnabled(false, { clear: true });
await m.stats({ from, to, by: "day" });
await memory.admin.stats({ from, to, by: "month" });
```

- `store`: `load(user) -> {data, rev} | null` (null only when there is no record: a record that cannot be read or
  decrypted must throw), `save(user, data, rev | null, purgeAt | null) -> boolean` (false: someone else wrote first),
  `due(now, limit) -> [user]` (records whose `purgeAt` has come), `count(user, day, counters)` (adds), `counts({user?, from, to}) -> [{user, day, …counters}]`,
  `forget(user)`. `data` is a string. `rev` changes with every save, and a record made again never gets a revision that an
  earlier one had: a random number or a new UUID for every save is enough, a counter that starts again at 1 is not.
- Encryption and the number of its key belong to the store: `data` is an opaque string to everyone else.
- `model({system, user, schema, signal}) -> {text, tokensIn, tokensOut}`. `schema` is a JSON schema of the reply as text,
  undefined with a core before 0.4.0: see The schema of the reply.
- `recall` and `learn` never throw because of the store, the model or the core: they give an empty result with
  `error: "<code>"`. Wrong arguments and the person's own edits do throw (`MemoryError` with `code`).
- `learn` reads, asks the model, then applies the answer to a **fresh** read and saves; when `save` says false it reads
  and applies again, three times at most, without asking the model again. Nothing changed: nothing is saved. For a
  person without a record it first saves an empty one, before the model is asked: see Forget.
- `learn` stops after `limits.learnMs` (20,000) or on `signal`; the codes are `timeout` and `aborted`.
- `recall` waits for the store no longer than `limits.recallMs` (300), then gives an empty block with `timeout`.
- A store that throws, a record that is damaged and one that is newer than the core are errors (`store`, `state`, `newer`),
  never an empty memory, and nothing is written over them.
- `forget` removes the record and the counters, and what began before it brings no note back: see Forget.
- `await memory.asks(message)` tells, without a model and without the store, that the person directly asks to remember
  or to forget. Then the app waits for `learn` first and answers after it; otherwise the two run side by side.
- `await memory.purge({ limit })` cleans records that are due and gives `{cleaned, failed, more}`; for a scheduled job.
- `notes.add(text)` asks the model for the group and the person; if that fails, the note is added without them.
- `learn` is meant to run beside the answer, not after it: work left for after the response may be lost.
- A wrong argument is the code `input`. Edits by hand give `{changes}`.
- When time runs out while a save is on its way, the note may still be written: it is then in the list, without the line
  under the answer.
- `purge` gives `more: true` when records beyond `limit` are due. A record that cannot be cleaned stays due and is counted
  in `failed`; `due` should give the oldest first.
- Memory switched off: `learn` does not call the model.
- `await memory.version()` gives `{version, contract, reads, writes}` of the core. Before its first use the core is asked
  this once; one that does not fit is the error `contract` from every call that needs the core, only `asks` says nothing
  as with any failure. See Versions.
- Statistics never delay or break an answer: writes go to `waitUntil` when given, otherwise they are awaited and their
  failure is ignored.

## Wrapper (Go)

A module of its own in `go/` (`github.com/limeflash/quipu-embed/go`, package `quipuembed`), for a server that is one
Go program. It does what the JavaScript wrapper does, with the same names, codes, limits and counters; everything in the
section above holds unless this one says otherwise.

```go
memory, err := quipuembed.New(quipuembed.Options{Wasm: wasm, Store: store, Model: model, Rules: rules})
defer memory.Close()
m, err := memory.ForUser(userID)                          // an empty id is an error
recalled := m.Recall(ctx, message)                        // Block, Used, Total, Err
learned := m.Learn(ctx, quipuembed.LearnInput{Message: message, Before: before, From: conversationID, People: people})
result, err := m.Undo(ctx, numbers)                       // Undone, Refused
notes, err := m.Notes.List(ctx)                           // Add, Import, Edit, Remove, Clear, Export
changes, err := m.Drop(ctx, []string{conversationID})
on, err := m.Enabled(ctx)
err = m.SetEnabled(ctx, false, quipuembed.EnabledOptions{Clear: true})
stats, err := m.Stats(ctx, quipuembed.Period{From: from, To: to, By: quipuembed.ByDay})
err = m.Forget(ctx)
owner, err := memory.Admin.Stats(ctx, period)
asked := memory.Asks(ctx, message)
purged, err := memory.Purge(ctx, limit)                   // 0: 100 records
core, err := memory.Version(ctx)                          // Version, Contract, Reads, Writes
```

**One dependency: [wazero](https://github.com/tetratelabs/wazero).** Go has no WebAssembly in its standard library.
wazero is written in Go, so the app still builds without cgo into one static file; it brings only `golang.org/x/sys`.
The other ways are worse: a second copy of the rules in Go would drift from the core, and other runtimes need cgo or a
second process. The core and the JavaScript wrapper stay without dependencies.

- **Errors.** `Recall` and `Learn` give one value, so that an app cannot fail an answer by passing an error on: the
  reason is in `Err`. Everything else returns an error. Each is an `*Error` with a `Code`; `CodeOf(err)` reads it. It
  wraps what the store or the model returned, for the app's own log. The wrapper never puts a note, a message or an answer in it.
- **Context.** Every call takes one. Cancelled: `aborted`. Out of time, by our limit or by the caller's deadline:
  `timeout`. `Limits.Learn` and `Limits.Recall` are durations. The store and the model get a context that carries the
  caller's values and ends in time; `Recall` and `Learn` return on time even when they ignore it, and what they leave
  behind starts no write after that. A `Save` that had already begun is the store's to stop: one that ignores its context may
  still commit after the caller was told `timeout`.
- **Tokens of a note written by hand** count even when the note is then refused or cannot be saved, as those of a
  `learn` do, in JavaScript too. Only after a `forget` nothing is counted.
- **The model** also gets the id of the person, so that an app can charge the call to the right budget.
- **Revisions** are `int64`, zero for "no record". A store must not give a record made again a revision that an earlier
  one had: a random number for every save is enough.
- **After the answer.** Counters and cleaning run in `Options.Background` when it is given (an app starts a goroutine it
  waits for before it closes the database), otherwise before the call returns. They do not stop when the caller's context
  is cancelled, and are given five seconds. Without `Background`, a store whose `Count` ignores its context can hold the
  answer up, which no limit prevents.
- **Time zone** is a `*time.Location`, UTC by default: a server may know only an offset, and a static program may have no
  zone database.
- **`Notes.Add` can go without the model** (`AddOptions.NoModel`), for notes moved from elsewhere and for an assistant
  that saves a note with a tool. The note gets the fallback group. JavaScript has no such option yet.
- **The core.** Bytes of the `.wasm` come from the app, are compiled on the first call and kept until `Close`. A compile
  that failed is tried again on the next call. An instance serves one call at a time, so there are as many as processors, four at most, made when needed; a caller waiting for one
  can be cancelled. An instance has at most 64 MiB. After a trap, a pointer outside the memory or a reply that is not a
  JSON object, the instance is thrown away and the call is `core`.
- **A call of the core has five seconds, an import five minutes**, with the making of its instance and without the
  compiling of the core. After that it is stopped, its instance is thrown away and the call is `core`; nothing is saved.
  The caller's context does not interrupt a call that has begun: `Recall` and `Learn` return on time (`timeout`,
  `aborted`), and the call ends behind them. The other operations return when their call does, so an `Import` may
  outlast the deadline of its context. A call that hangs keeps one of the instances until its limit; there are as many as
  processors, four at most. `Close` gives the calls that run five seconds and then stops them, an import too; only a
  compiling that has begun is waited for to its end.
  The limit is for a core that loops for ever, which no released core was seen to do. Go cannot interrupt machine code, and its garbage
  collector waits for it, so one such call would stop the whole program, its timers too. The check wazero needs
  (`WithCloseOnContextDone`) goes back to Go on every turn of a loop. That makes a call three to seven
  times slower. Measured with 200 notes on a busy desktop (Ryzen 7 7800X3D, store in memory), without the check and with it:

  | | Notes of 60 characters | Notes of 400 |
  |---|---|---|
  | `Recall` | 4 → 19 ms | 17 → 94 ms |
  | `Learn`, without the model's time | 11 → 45 ms | 39 → 195 ms |
  | `Import` of all 200 | 0.2 → 1.0 s | 1.4 → 6.9 s |

  The first call, which compiles the core, stays at 32 ms. An app with many long notes on a slow server
  may need a higher `Limits.Recall` than 300 ms. An import takes longer the more notes the person has: with
  `Limits.Notes` at 1200, 200 long ones took over a minute; smaller portions take less each. wazero has a compiler for
  amd64 and arm64 on the usual systems. Elsewhere it interprets: 200 long notes took 83 s to import, 1.1 s to recall and
  2.2 s to learn from on the same desktop, so on a weak 32-bit processor even a call of a `Learn` may not fit into five seconds.
  JavaScript has no such limit: there a core that loops holds its thread.
- A panic in the app's store or model becomes `store` or `model`: they run in goroutines the app cannot guard.
- **Statistics as JSON** keep the names of JavaScript, with two differences: failures are in `failed` by code
  (`{"failed":{"model":1}}`) instead of `failed_model`, and `people` is left out when it is zero.
- `quipuembed/embedtest` is the store in memory and the scripted model.

**Projects are kept apart** by the store: a `Memory` knows one store, and nothing is shared between two of them. An app
that keeps several projects in one database gives each its own store value, bound to the project, or puts the project into
the id of the person. The core keeps nothing between calls.

## Forget

For the wrappers in JavaScript and Go, since 0.4.0. The native API has its own way, described there.

**The promise: no note comes back from work that began before a `forget`.** Inside one `Memory` this holds always. Between
processes over one store it holds for work that found a record, and for a person who had none from the moment the work has
saved an empty one. **The exception** is a `forget` in the milliseconds before that save, in another process: the
note can then still be written. See What remains, which also names what has to be true of the store and of the other processes.

Until 0.4.0 notes did come back. A call loads the record, works, for up to 20 seconds when it asks the model, and saves
with the revision it loaded. After a `forget` there is nothing to compare: "there was no record" is true again, and a
retry takes the empty place, or the record somebody began meanwhile, for the one it knew.

### How a call notices

Two rules, and both live in the store, so they hold between processes:

1. **A note is only ever saved over a revision.** A save with `rev: null` writes nothing but an empty record. A call
   that may write and finds no record begins one: it saves `{"v":1,"on":true,"epoch":<random>,"next":1,…}` with no
   notes, and goes on from there. When that save says false, somebody else has begun the record, and the call takes theirs.
   When theirs is gone again by then, the call ends with `conflict` and begins no other.
2. **A record knows which life it belongs to.** Its `epoch` begins at a random whole number from 2^32 to 2^52, and
   `clear`, `drop` and `switch` add one to it as before. A call keeps the `epoch` it began with. A later read, of the
   answer or of a retry, belongs to the same life when its `epoch` is the same or up to 2^20 higher. No record, or
   one of another life: the person was forgotten, the call writes nothing and **begins no record again**.

The check and the save cannot be torn apart: a `forget` between them removes the revision, and the save is refused.

Revisions alone would not do. After a save by another device and after a `forget` with a new record the revision is
"another one" in both cases; the first must merge, the second must not. `epoch` tells them apart, and the core
already refuses an answer when it differs from that of `seen` (`stale`), in every release so far.

This is no new format. The field, its type and its meaning, "equal, or something was erased", are the same, and every core
since the first reads any whole number from 1 to 2^53 - 1 there. The text for the model does not have it.
The wrapper takes the empty record from the core (`prune` of nothing) and only puts the number in; the core has
no source of random numbers. `now` instead of a random number would be worse: two processes, or a clock set back, can have the same.

**Inside one `Memory` there is also a count.** `forget` adds one to the count of the person before it asks the store to
erase. A call that finds another count than the one it began with saves no note and no counters. This needs no lock: a call looks at the count after its empty record is
saved and before each save of notes, so either it sees the new count, or its record was there before `forget` erased it.
The call takes the count first of all, before it asks the app for its rules.
The program keeps the id and a number for each person forgotten since it started, as the native API does.
When the store then fails to erase, `forget` is an error and the calls that ran have stopped all the same: the person asked for that.

### What each call does

| Call | No record at the start | Forgotten meanwhile |
|---|---|---|
| `learn` | begins one before the model is asked | empty result, `error: null`, as until now |
| `notes.add` | a dry run, then begins one, then asks the model | the error `stale` |
| `notes.import` | begins one before the core works, which can take seconds | the error `stale` |
| `clear`, `drop`, `setEnabled` | begins one, then changes it | the error `stale` |
| `notes.edit`, `notes.remove`, `undo` | writes nothing, as until now | the error `stale` |
| `recall`, lists, `export`, `enabled`, `stats`, `asks` | write nothing | give what they had read |
| cleaning after `recall`, `purge` | writes nothing | writes nothing: it makes only smaller what it has just read |

- **Forgotten in another process before the call has read anything**: for it the call begins after the `forget`. An edit then
  finds no note (`id`), an undo no change (`gone`).
- **`stale` is a new error** of the edits by hand: the note was not written, because everything was erased after the call
  began. Until now it was only a refusal.
- **`clear`, `drop` and `switch` beside a `learn`** win as before, by `epoch`.
- **Beside a `notes.add` that asks the model** a `clear` did not win: the note was written after it. Now any change of
  `epoch` ends such an `add` with `stale`. The record does not say whether it was a `clear`, a `drop` or a `switch`, so an
  `add` can also fail because a conversation was dropped in the same second or two. The app is told and can repeat it; a note
  that returned after "clear" would say nothing. Without the model (`NoModel` in Go), and in an import, a changed `epoch` of the same life merges as before.
- **Two devices** that write at once merge as before, also when both send the first message of a new person: one begins the record, the other goes on with it.

### What it costs

- **One more save, once in the life of a record**, about 110 bytes, before the first question to the model. An edit or an
  import also reads once more then. A person who has a record pays nothing: the same loads and saves as before.
- **An empty record for people from whom nothing was learned**, also when the model failed. Counters with the id of the
  person were there already, one row for each day. `forget` removes both. An app that counts records to know how many
  people have notes must look at `stats` instead. `export` gives an empty record where it gave null.
- `purgeAt` of an empty record is null, so `due` never names it.
- **Dry runs** and refused notes begin nothing. An import in which every note is refused or that fails as a whole (too many notes, a core too old for it) leaves an empty record.
- **Memory switched off** is a record, so `learn` finds one, asks no model and saves nothing.
- **Statistics** do not change: the empty record is not counted. A store that cannot write now fails a first `learn` before the model is paid for.

### What remains

- **Between processes, a `forget` for a person who has no record**, in the milliseconds between a call's reading of nothing and
  its save of the empty record. The erasing of nothing leaves no trace that another process could see, so for it the call begins
  when its empty record is saved. Inside one `Memory` the count covers this. Only a trace that `forget` leaves could close it: see below.
- **Counters have no revision.** A call that finds out that the person was forgotten counts nothing. One that had finished, or a
  `recall`, or a `learn` whose model failed or ran out of time and which did not read the record again, can still add its numbers after a
  `forget` in another process; inside one `Memory` only in the instant between the look at the count and the write. That is a row with numbers and the id of the person, never text; the next `forget` removes it.
- **An empty record** can be left after a `forget` in the same way: a random number, no notes.
- **A save that ignores its limit of time** writes no note after a `forget`: it carries a revision that is gone. The save of an
  empty record carries none, so that record may come late; the call has ended by then and adds nothing to it.
- **Wrappers from before 0.4.0 beside new ones.** The old one can still bring a note back when it found no record. When it
  had read a record begun by a new one, the core refuses the answer of a `learn` after a `forget`, but its `add` and `import` still
  write into the empty place. The new one does not recognise a record
  that an old one made again when it knew one that an old one began: both begin at 1. So the promise holds when every process has
  the new wrapper, for older records too: a small `epoch` is never in the life of a new one.
- **The native API begins records at 1** and guards them within its process only. Beside it over one store the promise does not hold.
- **A store that uses a revision twice** breaks this, and could already write an old record over a new one. The rule was written
  down for Go and Rust only; now it is for JavaScript too.
- **A store that reads from a copy which lags behind** may show an earlier `epoch`. The call then takes the person for
  forgotten and writes nothing. Reads must see the latest save.
- **Chance**: another life is taken for the same one when the new number falls into the 2^20 after the old: once in four thousand million times that a `forget` and a new record meet a running call.
- Copies that the store keeps, backups and logs, are the business of the app. An app that repeats a call after a `forget` begins new work.

### Other ways

| | Why not |
|---|---|
| The empty record, compared by revision only | Cannot tell a record made again from a save by another device |
| `forget` leaves a mark in place of the record | Closes the first window above, but the id of everyone who asked to be forgotten stays for ever; "a mark appeared" looks like "another device began a record", so a first message would be lost or a note would return; and erasing and marking are two steps of the store, with a gap between them |
| Counts of `forget` in the program, with a lock, as in the native API | Holds in one process only, and servers run several |
| A new method of the store, for example "save unless forgotten since" | Closes everything, but every app has to write it, and until it does nothing is protected |
| Load again just before the save | Makes the gap shorter and closes nothing |

### Tests

Each sequence runs in both wrappers with one `Memory` and with two over one store, and against the wrappers of 0.3.1 they fail. With two, those with a new record also fail when only the random number is taken
out: `forget` while the model thinks, and right before a save, for `learn`, `add` and `import`, with a record, without one, and
with a new record begun by another call; `clear`, `drop` and `switch` beside an `add`; `undo` and edits; counters after `forget`; two
first messages at once, which must both be kept. For two of them, "no record" and `forget` before the very first save, the
test states the gap described above.

## Native API (Rust)

For a program in Rust, for example a desktop app with one user and SQLite. It does what the Go wrapper does, with the
same names, codes, limits of notes and counters; everything in the sections above holds unless this one says otherwise.
The core is linked in: no WebAssembly, no `.wasm` to carry. Since 0.4.0.

```toml
quipu-embed = { git = "https://github.com/limeflash/quipu-embed", tag = "v0.4.0" }   # Rust 1.100 or later
```

```rust
let memory = Memory::new(store, Options { rules, ..Options::default() });   // Clone, Send + Sync
let m = memory.user("me")?;                                  // an empty id is an error
let asked = memory.asks(&message);                           // the person asks to remember or to forget
let recalled = m.recall(&message);                           // block, used, total, error

match m.prepare_learn(LearnInput { message, before, from, people }) {
    Prepared::Ask(learning) => {                             // Send + 'static: may go to another thread
        let reply = ask_model(learning.request())?;          // the app's own call: system, user, schema
        let learned = learning.apply(reply);                 // changes, refused, asked, error
    }
    Prepared::Done(learned) => {}                            // memory is off, or it failed: see learned.error
}

let undone = m.undo(&numbers)?;                              // undone, refused
let notes = m.notes().list()?;                               // add, prepare_add, import, edit, remove, clear, export
let changes = m.drop_conversations(&["c42"])?;
let on = m.enabled()?;
m.set_enabled(false, true)?;                                 // the second: also remove every note
let stats = m.stats(&Period { from, to, by: Step::Day })?;
m.forget()?;
let purged = memory.purge(100)?;                             // cleaned, failed, more
```

### Packages

The repository is a workspace of two packages, both without crates:

- **`quipu-embed`**, at the root: the core and this API, an ordinary Rust library. It exports no C symbol. `call` stays.
- **`quipu-embed-wasm`**, in `wasm/`: `qe_alloc`, `qe_call` and `qe_out` over `quipu_embed::call`, a `cdylib` whose file
  is still named `quipu_embed`. It is a default member, so `cargo build --target wasm32-unknown-unknown --release` at the
  root gives the same `target/wasm32-unknown-unknown/release/quipu_embed.wasm` as before.

A Rust app depends on the first and never builds the second, so there is nothing to switch off. The other way, one
package with the exports behind a feature, was tried and is worse: Cargo cannot leave out `cdylib` for a dependency, so
every app also links a `quipu_embed.dll` (`.so`, `.dylib`) that nobody uses, for each of its targets. Tried with 0.3.0
on Windows:

| | One package | Two |
|---|---|---|
| The `.wasm` | 137,909 bytes | 119,378 bytes |
| A stray library built for an app that depends on it | yes | no |

This API is left out of `wasm32-unknown-unknown`, which has no clock, so the `.wasm` cannot grow by it.

### From types to the core

The API fills the tree that the core's JSON is parsed into and calls the same entry (`answer`) with it, then reads the
types from the tree of the reply. It makes no text of the request or the reply; only the record is text, because the store
keeps text. So there is one entry for every language, no rule is written twice, and the shared cases and the test
with broken requests cover it. Calling the functions behind it with types would save little. Measured with 200 notes
through `call`, which does make the text both ways, so this is the upper bound (a desktop, release build, median of 200):

| | Notes of 60 characters (record 52 KB) | Notes of 400 (174 KB) |
|---|---|---|
| `recall` | 1.6 ms | 9.0 ms |
| `prepare` | 1.4 ms | 8.1 ms |
| `apply` | 2.3 ms | 8.6 ms |
| of it, parsing the text of a record once | 0.3 ms | 0.4 ms |

Through this API, with `MemoryStore`, on the same desktop, 199 other notes of the same lengths (median of 200). A database adds
its own time:

| | Notes of 60 characters (record 56 KB) | Notes of 400 (159 KB) |
|---|---|---|
| `recall` | 1.2 ms | 4.6 ms |
| `prepare_learn` | 1.2 ms | 4.8 ms |
| `apply` | 1.3 ms | 4.1 ms |

### Learn in two steps

`prepare_learn` reads the record and gives the request. The app calls its model as it likes: blocking, async, with its own
limit of time. `apply` takes the reply, checks it against a **fresh** read and saves. `Learning` owns all it needs,
the record that was shown included.

- **Dropped, it writes nothing**, neither a note nor a counter. This is how an app cancels. Once `apply` has begun it runs
  to its end; it is a matter of milliseconds, and what it did can be undone.
- `learning.failed(code, tokens)` instead of `apply` counts a model that failed (`Code::Model`), ran out of time
  (`Code::Timeout`) or was cancelled (`Code::Aborted`). Any other code counts as `Code::Model`. Calling it is optional.
- Both take the `Learning` by value: one answer is applied once.
- **A `Learning` lives one hour.** In Go the limit of time bounds it; here an app could keep one for a week. When `apply` is called later than an hour after `prepare_learn`, it changes nothing and says `timeout`. The time is that of `Options::now`, so sleep of the computer
  counts, and a clock that was set back by more than an hour ends it as well. What this keeps out:
  - What `clear`, `drop_conversations` and `set_enabled` did stands for ever: `epoch` only grows and is in the record.
  - After `forget` there is no record and no `epoch`. The `Memory` remembers, while the program runs, that it forgot this
    person, and a `Learning` from before writes nothing, even when a new record was begun meanwhile.
  - An undone or removed message is in `forgotten` until 200 others came after it. For its own late answer to bring a note back, the
    person would have to undo or remove notes of 200 other messages within that hour, while the same message is being learned a second time.
    Go has the same gap, within its 20 seconds.
- **Lost races** are those of Go: when `save` says false, `apply` reads and applies again, three times at most, then the
  error is `conflict`; the model is not asked again. The edits by hand and `undo` do the same.
- **Undo on another thread while a `learn` is under way**: whichever saves second reads again. A message whose change was undone is in
  `forgotten`, so its own late answer adds nothing. A note that the undo changed no longer has the text the
  model saw, and a `replace` of it is refused as `id`.
- `clear`, `drop_conversations` and `set_enabled` win over a `learn` that began earlier (`stale`). When the record was there and is
  gone after `forget`, nothing is written.
- **`forget` wins over everything that began before it**: a `learn`, a note by hand, an import, a switch, a counter that waits in
  `background`. A `learn` then gives an empty result, the others the error `stale`. The look at whether the person was forgotten
  and the save are one step: a lock is held for both, and `forget` waits for it. So a store must not call the `Memory` it serves.
- **This holds within one `Memory`, its clones and those of `with_rules`, so in one process.** Two running copies of an app,
  or two values of `Memory::new`, over one database do not know what the other forgot: a `learn` in one can write its note
  as a new record after a `forget` in the other. An `Adding` in one also does not know of a `clear` in the other. The rest is
  safe between processes, because the store compares revisions and the record itself says what was cleared, dropped or
  switched. An app that can run twice should let only one copy run, or erase in the copy that learns.
- `recall` and `learn` never give a `Result`: the reason is in `error`, so that `?` cannot fail an answer.

**A note written by hand** has the same two steps when the model should choose its group and person:
`notes().prepare_add(text, people)?` gives an `Adding` with `request()`, `apply(reply)` and `without_model()`. A note
the core refuses, a password for one, is an error before there is a request. An answer that cannot be read adds the note
without a place. A dropped `Adding` writes nothing, so after a failed model the app calls `without_model()`, or the person's note
is lost. An `Adding` lives an hour too, then both are the error `timeout`. When the person cleared or forgot everything
after `prepare_add`, both are the error `stale`: the note was written before that. `notes().add(text)` never asks the model.

### The schema of the reply

`ModelRequest` is `{system, user, schema}`. `schema` is a JSON schema of the reply as text, for llama-server
(`response_format`, `json_schema`) and for APIs with structured output. For `prepare`, with groups and people:

```json
{"type":"object","properties":{
  "said":{"type":"array","items":{"type":"string"}},
  "changes":{"type":"array","items":{"anyOf":[
    {"type":"object","properties":{"do":{"type":"string","enum":["add"]},"text":{"type":"string"},
      "group":{"type":"string","enum":["taste",""]},"person":{"type":"string","enum":["u7",""]},"quote":{"type":"string"}},
     "required":["do","text","group","person","quote"],"additionalProperties":false},
    {"…":"replace: the same with an integer id after do"},
    {"…":"remove: do, id, quote"}]}}},
 "required":["said","changes"],"additionalProperties":false}
```

- **It guards the form only.** Every check of the core stays, and a reply made without it is read as before.
- `said` stands first, and the model must write it first: see What the model is asked. llama-server writes required
  properties in the order of the schema. **So an app must put the schema into its request as text.** A JSON library that
  sorts the keys, as `serde_json` does by default, would put `changes` before `said`.
- Every property is required and the ids of groups and people are an `enum` with an empty string, because strict
  modes of APIs want all of them. Empty means what a missing one means,
  in every core so far: the fallback group, no person, or for a `replace` those of the note.
- `id` is any integer, not a list of the notes shown: a model that must choose from a list would name a wrong note that
  exists, and the check would let it pass.
- It uses only `type`, `properties`, `required`, `additionalProperties`, `items`, `anyOf` and `enum`, which llama.cpp
  turns into a grammar. llama-server took it: 2640 replies of three small models, each of them whole and of the right form
  (Local models, below).
- **Give the model a limit of tokens for the reply** (`max_tokens`, 1000 for example). Held by a grammar, a small model can go on
  adding to a list until its context is full. A reply that was cut in the middle is not whole JSON: the error is
  `answer`, as in Go, and nothing is saved.
- llama-server does not add the schema to the prompt. The system and the user text stay as they are, byte for byte.

**In the core** it is an optional argument of `prepare` and `sort`: with `"schema":true` the reply also has `schema`, a
string. An older core ignores the argument, an older wrapper does not send it, and the contract stays 1. It is not in
every reply although The promise allows that: the shared cases of earlier releases compare whole replies, and
`scripts/compat.sh` runs them against the core of now.

**JavaScript and Go** ask for it too and pass it to the app's model: `model({system, user, schema, signal})`,
`ModelRequest.Schema`. In Go it is a `string`, so that a `ModelRequest` can still be compared; it is empty, in JavaScript undefined, with an
older core. An app that does not look at it notices nothing.

### Store

```rust
pub trait Store: Send + Sync {
    fn load(&self, user: &str) -> Result<Option<Record>, StoreError>;            // Record { data: String, rev: i64 }
    fn save(&self, user: &str, data: &str, rev: Option<i64>, purge_at: Option<u64>) -> Result<bool, StoreError>;
    fn due(&self, now: u64, limit: usize) -> Result<Vec<String>, StoreError>;    // the oldest first
    fn count(&self, user: &str, day: &str, counters: &[(String, u64)]) -> Result<(), StoreError>;
    fn counts(&self, query: &CountsQuery) -> Result<Vec<CounterRow>, StoreError>;
    fn forget(&self, user: &str) -> Result<(), StoreError>;
}
```

`StoreError` is `Box<dyn std::error::Error + Send + Sync>`. The meaning is that of Go: `None` only when there is no
record, `rev: None` for a new one, `Ok(false)` when someone else wrote first, and a record made again never gets a
revision that an earlier one had. Times are milliseconds since 1970. `Arc<S>` is a `Store` too, so the app can keep its own handle.

For SQLite, with any binding:

```sql
PRAGMA secure_delete = ON;   -- else the text of a removed note stays in free pages of the file
PRAGMA journal_mode = WAL;   -- or one connection for all threads; else writers may get "database is locked"
PRAGMA busy_timeout = 1000;

CREATE TABLE memory (user TEXT PRIMARY KEY, data TEXT NOT NULL, rev INTEGER NOT NULL, purge_at INTEGER);
CREATE INDEX memory_due ON memory (purge_at) WHERE purge_at IS NOT NULL;
CREATE TABLE memory_count (user TEXT, day TEXT, name TEXT, value INTEGER NOT NULL, PRIMARY KEY (user, day, name));

-- save, rev None; true when one row was written
INSERT INTO memory VALUES (:user, :data, random(), :purge_at) ON CONFLICT DO NOTHING;
-- save, rev Some; true when one row was written
UPDATE memory SET data = :data, rev = random(), purge_at = :purge_at WHERE user = :user AND rev = :rev;
-- due
SELECT user FROM memory WHERE purge_at <= :now ORDER BY purge_at LIMIT :limit;
-- count, for each counter, in one transaction
INSERT INTO memory_count VALUES (:user, :day, :name, :value)
  ON CONFLICT DO UPDATE SET value = value + excluded.value;
-- counts; a CounterRow for each row will do, or one for each user and day
SELECT user, day, name, value FROM memory_count
  WHERE day BETWEEN :from AND :to AND (:user IS NULL OR user = :user);
```

With a write-ahead log the old text also stays in the `-wal` file until a checkpoint. Backups are the app's business.

### What differs from Go

- **No limits of time.** Nothing here starts a thread. `recall` takes as long as the store does: give the database a short
  `busy_timeout`. The model's time belongs to the app.
- **Purge at start.** The app does not run all the time, so it calls `purge` when it starts, on a background thread, and
  once a day while it runs. It is cheap when nothing is due: one question to the store. `recall` cleans as well. While the app is
  closed, the text of a removed note can outlive its day until the next start.
- **After the answer.** Without `Options::background` counters and cleaning run before the call returns, so **every `recall` writes
  to the disk before the answer begins**. A desktop app should give a `background`
  (`Fn(Box<dyn FnOnce() + Send>)`), one that hands the job to a thread of its own, as the example does. What fails there is ignored, and a job lost when the app closes loses numbers, never notes.
- **Codes** are one enum, `Code`, `#[non_exhaustive]`, with `Other(String)` for one that this version does not know,
  such as a counter `failed_<code>` that a later version wrote. `Error` has `code()` and the store's error as its `source()`. Printed,
  with `{:?}` too, it shows only the code: what a store says may hold anything.
- **The day** of the statistics is that of UTC, or of `Options::utc_offset`, a function from a time to minutes, because the
  standard library knows no time zones. `Options::now` replaces the clock.
- **Rules** are one value for a `Memory`. An app with rules that differ makes others with
  `memory.with_rules(&rules)`: they share the store and what is known of `forget`.
- **No statistics of the owner** (`Admin`): there is one user. `CountsQuery::user` is already an `Option`, so they can come
  later without a change to `Store`.
- **Contract and version** need no check: the core is part of the program. `memory.version()` gives them all the same.
- Structs the app fills in (`Options`, `Rules`, `Group`, `Person`, `Limits`, `LearnInput`, `ModelReply`, `Tokens`, `ImportNote`, `Period`) have a `Default`. Write
  `..Default::default()`: a new field in them is not counted as a breaking change. Structs and enums it reads are `#[non_exhaustive]`, but for `Prepared`, which has two outcomes and no third.

**Learn only from what the person writes to the assistant.** Never give `learn` a transcript of a call or a meeting, an
email or a document: other people speak there, a quote of theirs passes the check, and it becomes a note about this person.

### Panics

The core must not panic on any input, and with `panic = "abort"` nothing would catch it: `catch_unwind` in `call` works
only when the app unwinds. (In WebAssembly it never worked either; there a trap ends the instance.) With unwinding, this API turns a
panic of the core into the code `core`. With `abort` it ends the app, so it is a defect to be kept out by tests:

- the test with thousands of broken requests calls the core without `catch_unwind`, with checks of overflow on;
- the shared cases and the same broken requests also run in the small program below, built with `panic = "abort"`;
- broken records and broken answers go through this API too;
- new code here may not use `unwrap`, `expect`, `panic!` or indexing; clippy refuses them. The core has 58 places
  that clippy calls possible panics (29 of arithmetic, 29 of indexing and slicing). They are left as they are, under the tests: this proves less than
  a core without them, but rewriting it is a risk of its own.

A panic in the app's store passes through to the caller. The lock around a save does not stay broken, so the `Memory` can still be used.

### Tests and example

- `quipu_embed::testing` has `MemoryStore` and `ScriptedModel`, like `embedtest`.
- `testing::check_store(&store)` checks the app's own `Store`, for one test in the app. It **writes into the store it is given** and
  wants an empty one: a database in memory or a file made for the test. It gives an error that says what is wrong: a new record written
  over one that exists; an old revision accepted, or refused with a change; a revision from before `forget` accepted; a text that
  comes back different; `due` in a wrong order, over its limit, or with a record that has no `purge_at`; counters that do not add up; a write
  lost when many threads save at once.
- `examples/assistant.rs`: recall before the answer, learn after it on a background thread, then undo. It needs neither a
  model nor a database.
- **A small program outside the workspace**, `consumer/`, depends on the package as an app does. CI builds and runs it on Linux, macOS and
  Windows, with unwinding and with `panic = "abort"`, in debug and release, and looks for `qe_alloc`, `qe_call` and `qe_out` among its symbols (`scripts/consumer.sh`).
- **Records between the languages**: `scripts/compat.sh` also gives this API the records that the core of now and each earlier
  one wrote, and gives them its own, and compares the texts. The wrappers for JavaScript and Go save the text of the core as it
  is, so this covers their records too.

### Local models

Three small models, Q4_K_M files, through llama-server (build b13735, four requests at once, temperature 0.3, no thinking, 1000
tokens for a reply), with the schema and without. The talks are those of What the model is asked: 20 made-up people, 240
messages in Russian, and the same talks translated into English. One try for each message. Of the messages 170 carry a lasting fact and 70 carry
none.

- **Read**: replies the core could use, of 240.
- **Noted**: messages with a lasting fact after which the notes changed, of 170. **Needless**: the same for messages without one, of 70.
- **Right**: changed habits the memory had right at the end, of 54. **Old**: the old habit still stood there, alone or beside the new one.
  The rest were in no note.
- **Kept**: habits that a single exception must not change, of 15.

| Model | Language | Schema | Read | Noted | Needless | Right | Old | Kept |
|---|---|---|---|---|---|---|---|---|
| Gemma 4 E2B | Russian | no | 222 | 58 | 22 | 17 | 15 | 3 |
| | | yes | 240 | 133 | 48 | 13 | 36 | 4 |
| | English | no | 232 | 65 | 27 | 9 | 22 | 4 |
| | | yes | 240 | 131 | 47 | 14 | 35 | 9 |
| Gemma 4 E4B | Russian | no | 238 | 89 | 21 | 34 | 12 | 7 |
| | | yes | 240 | 145 | 41 | 37 | 14 | 8 |
| | English | no | 240 | 83 | 23 | 40 | 4 | 5 |
| | | yes | 240 | 138 | 41 | 35 | 13 | 9 |
| Qwen3.5 4B | Russian | no | 238 | 101 | 26 | 28 | 12 | 9 |
| | | yes | 240 | 100 | 28 | 24 | 9 | 7 |
| | English | no | 240 | 121 | 26 | 25 | 14 | 8 |
| | | yes | 240 | 120 | 26 | 28 | 12 | 10 |

- **Gemma 4 E4B is the one to take of these three.** A large model in the cloud had 43 to 46 right on the same Russian talks.
- **Gemma 4 E2B is too weak for changed habits**: with the schema about two thirds of the old ones stayed.
- **The schema makes every reply readable.** With it both Gemma models note about twice as much, facts and needless things alike.
  It does not clearly give more right changes, and it makes no clear difference for Qwen.
- A reply took 1 to 2 seconds on a desktop graphics card with 16 GB, with four at once.

**`limits.block`.** Gemma 4 E4B, Russian, with the schema; every person began with 200 notes about other things, 9249
characters together, so that the limit decided what the model saw:

| `block` | Longest request, tokens | Noted | Needless | Right | Old | Kept |
|---|---|---|---|---|---|---|
| no other notes | 771 | 145 | 41 | 37 | 14 | 8 |
| 500 | 802 | 145 | 41 | 36 | 16 | 10 |
| 1500 | 1142 | 153 | 39 | 31 | 18 | 9 |
| 3000 | 1627 | 148 | 41 | not judged | | |
| 6000 | 2677 | 146 | 33 | 24 | 25 | 7 |

**For a small local model set `limits.block` to 1500.** More notes in the request did not help it: with 6000 it replaced fewer old
notes. 500 did no worse in this test, but the other notes had nothing to do with the talks, which makes the right ones easy to
choose, and the same limit cuts what `recall` gives the assistant. That side was not measured. Beside the request there must
be room for the reply; a long message or previous reply makes the request longer than here. The default stays 6000.

What this does not show: each row is one run, so differences of a few mean nothing; the people are made up; English is a
translation, and the judges were checked on Russian only; other sizes of these models, other quantizations and other
languages were not tried. It took 2248 calls of models in the cloud, for translating and judging.

## Versions

An app may replace the core (`.wasm`) apart from its own program, and go back to the earlier one, without losing
notes.

**One version number** for the core and the wrappers: `Cargo.toml` (both packages take it from there), `js/package.json`, `Version` in the Go package
and the first heading of `CHANGELOG.md` say the same, and CI checks it. A release is the tag `vX.Y.Z`. Go looks for a
module in a folder under a tag of its own, so the same commit also gets `go/vX.Y.Z`.

**The call `version`** needs no state:

```json
{"ok":true,"version":"0.4.0","contract":1,"reads":[1],"writes":1}
```

`contract` is the number of the agreement between a core and a wrapper: the calls, their arguments and replies, and
the parts of a record a wrapper looks at (`on`, `notes`, `log`, and since 0.4.0 `epoch`). `reads` are the record formats (`v`) this core reads,
`writes` the one it writes.

**Before its first use of a core a wrapper asks for this**, and refuses a core whose contract it does not name with
the error `contract`, before a note is given, changed or sent to the model. This version names 0 and 1. A core from
before 0.2.0 does not know the call and answers `input`: that is contract 0, with no version (null, in Go an empty
string), and it reads and writes format 1. The wrapper works with it. An answer that is neither is the error `core`.

### The promise

1. A wrapper works with every core whose contract number it names. With the same number any core works with any
   wrapper, whichever of them is newer.
2. The contract number grows only with a change that breaks this. A new call, a new optional argument, a new field in
   a reply and a new error code do not: a wrapper ignores a field it does not know, gives a code it does not know as
   `core`, and does without a call that an older core lacks.
3. A core reads every record format that an earlier release wrote.
4. From 0.2.0 on a core never drops what it does not know. A record that is newer than the core is the error `newer`, and no call
   gives a state for it, so there is nothing to write over it with.
5. A core writes a new format only when the release before it already reads that format. So the records never stand in
   the way of going back one release.
6. The call `version`, its four fields and the three functions of the ABI stay the same in every contract from 1 on.
7. A patch release (the last number) changes neither the contract nor the format it writes. The changelog names every
   release that does.

The wrappers from before 0.2.0 ask nothing. They work with cores of contract 1 and call the error `newer` `core`; they
must not be given a core of a later contract.

### Record formats

The number is `v`. **Format 1 is closed**: it has exactly the fields shown in State. A new field, a new value of `do`
or `source`, or a new meaning of an old field gets a new number, always. Cores from before 0.2.0 are the reason: they
refuse another `v`, but lose an unknown field inside format 1 in silence.

- `newer`: `v` is a whole number above all that the core reads, or a record of a format it reads has a field it does
  not know: in the record itself, in a note, in a log entry or in its `prev`. This is said even when something else in
  the record is wrong as well. The app leaves the record as it is and takes a core that fits.
- `state`: the record is damaged in any other way.

### Replacing the core

1. Make a second memory with the new file and ask for its version. `contract`: this core needs another wrapper.
2. Its `reads` must have the format of every record in the store, that is the `writes` of every core that has saved
   there.
3. The same two steps decide about going back. A core with contract 0 must not come back once a core that writes
   another format than 1 has saved a record: it would call those records damaged (`state`). It would leave them as
   they are, but the person has no memory until a core that fits returns.

### Releases

A tag `vX.Y.Z` starts a workflow that runs all checks, compares the tag and `go/vX.Y.Z` with the version in the files,
and attaches the `.wasm` that was tested, with its SHA-256. Both tags are pushed together, and never moved: Go keeps
the first content it saw.

CI also builds the cores of the earlier releases, and the one of `21e09cd1` that apps still run, and checks both ways: what one core wrote the other reads with the
same contents, the wrappers of now run their tests with the core of then, and the wrappers of then with the core of
now.

**The same bytes again.** The released core is built on Linux by the compiler that `rust-toolchain.toml` names. The
same commit gives the same bytes on Linux and macOS, in any folder, and CI compares them. Two things change them, both
only the names of source files kept for panic messages:

- Windows writes `src\state.rs` for `src/state.rs`. A core built there works the same and has another SHA-256.
- With the component `rust-src` installed the compiler writes the full path of its own folder, which often has the
  name of the user in it. Compare, and hand out, only cores built without it (`rustup component list --installed`
  shows it), or take the released file.

A new version number alone also gives another file, with the functions in another order: Cargo puts the number into the
names the compiler sorts them by.

## Statistics

One row of counters per person and day, in the time zone given to `createMemory`. **Never any text.** Counters:
`answers`, `withMemory`, `added`, `replaced`, `removed`, `undone`, `edited`, `tokensIn`, `tokensOut`, `recallMs`,
`learnMs`, `learns`, `turnedOn`, `turnedOff`, and `failed_<code>`. `added`, `replaced`, `removed` and `undone` count what
the model did and what was undone of it, so their ratio shows mistakes; everything done by hand is `edited`. An import counts nothing.

`stats` gives data ready to draw: `{from, to, by, totals, previous, series}`. `previous` is the period of the same
number of days just before, also by month; `series` has a point for every day or month, with zeros where nothing happened. For a person also
`notes: {total, groups}` and `changed`: the latest notes that have a `before`. For the owner also `people` (distinct),
in totals, previous and every point, and `rates: {withMemory, undone, failed}` (null when there is nothing to divide).

## Trying it without a model

`quipu-embed/testing` gives a store in memory and a scripted model, so screens and servers can be built against the real
rules with no key and no network. For Go it is the package `embedtest`.

## Not here yet

Search by meaning, expiry of notes.
