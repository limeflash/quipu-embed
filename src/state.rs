//! The record of one person and the settings of the app: the one place that reads them from JSON
//! and writes the record back.

use crate::{
    Reason,
    json::{MAX_NUMBER, Value, object},
};

pub const DAY: u64 = 86_400_000;
/// The formats of a record, its `v`. A new field, a new value or a new meaning is a new format:
/// cores from before 0.2.0 lose an unknown field inside format 1 in silence.
pub const READS: [u64; 1] = [1];
pub const WRITES: u64 = 1;
const LOG_CAP: usize = 50;
const FORGOTTEN_CAP: usize = 200;

/// Who wrote a note or made a change.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum By {
    Model,
    User,
}

impl By {
    pub fn name(self) -> &'static str {
        match self {
            By::Model => "model",
            By::User => "user",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Operation {
    Add,
    Replace,
    Remove,
}

impl Operation {
    pub fn name(self) -> &'static str {
        match self {
            Operation::Add => "add",
            Operation::Replace => "replace",
            Operation::Remove => "remove",
        }
    }

    pub fn named(name: &str) -> Option<Operation> {
        [Operation::Add, Operation::Replace, Operation::Remove]
            .into_iter()
            .find(|operation| operation.name() == name)
    }
}

fn has_unknown(value: &Value, known: &[&str]) -> bool {
    matches!(value, Value::Obj(members)
        if members.iter().any(|(key, _)| !known.contains(&key.as_str())))
}

/// Every one of these fields and nothing more: of a field given twice, one would be lost.
fn has_each_once(value: &Value, keys: &[&str]) -> bool {
    matches!(value, Value::Obj(members) if members.len() == keys.len())
        && keys.iter().all(|key| value.get(key).is_some())
}

#[derive(Debug, Clone)]
pub struct Note {
    pub id: u64,
    pub text: String,
    pub group: String,
    pub person: String,
    pub source: By,
    /// The app's id of the conversation; empty for a note written by hand.
    pub from: String,
    pub quote: String,
    /// The text the model replaced, and the conversation that text came from.
    pub before: Option<String>,
    pub before_from: String,
    /// The fingerprint of the message the note came from; empty for a note written by hand. An
    /// imported note has that of its text.
    pub message: String,
    pub created: u64,
    pub changed: u64,
}

impl Note {
    const KEYS: [&str; 12] = [
        "id",
        "text",
        "group",
        "person",
        "source",
        "from",
        "quote",
        "before",
        "beforeFrom",
        "message",
        "created",
        "changed",
    ];

    /// Moved in from the app: of the notes with the source `user` only these have a fingerprint.
    pub fn imported(&self) -> bool {
        self.source == By::User && !self.message.is_empty()
    }

    fn read(value: &Value) -> Option<Note> {
        let text = |key| value.get(key)?.as_str().map(str::to_owned);
        let number = |key| value.get(key)?.as_number();
        if !has_each_once(value, &Self::KEYS) {
            return None;
        }
        Some(Note {
            id: number("id").filter(|id| *id > 0)?,
            text: text("text")?,
            group: text("group")?,
            person: text("person")?,
            source: match value.get("source")?.as_str()? {
                "model" => By::Model,
                "user" => By::User,
                _ => return None,
            },
            from: text("from")?,
            quote: text("quote")?,
            before: match value.get("before")? {
                Value::Null => None,
                before => Some(before.as_str()?.to_owned()),
            },
            before_from: text("beforeFrom")?,
            message: text("message")?,
            created: number("created")?,
            changed: number("changed")?,
        })
    }

    fn write(&self) -> Value {
        object([
            ("id", self.id.into()),
            ("text", self.text.as_str().into()),
            ("group", self.group.as_str().into()),
            ("person", self.person.as_str().into()),
            ("source", self.source.name().into()),
            ("from", self.from.as_str().into()),
            ("quote", self.quote.as_str().into()),
            ("before", self.before.as_deref().into()),
            ("beforeFrom", self.before_from.as_str().into()),
            ("message", self.message.as_str().into()),
            ("created", self.created.into()),
            ("changed", self.changed.into()),
        ])
    }
}

/// The `changed` of a note after a change made at `now`. It always moves forward, so that the
/// note alone tells whether it was changed again, even within one millisecond.
pub fn changed_at(now: u64, previous: Option<&Note>) -> u64 {
    previous.map_or(now, |note| now.max(note.changed + 1).min(MAX_NUMBER))
}

/// One change in the log: enough to undo it.
#[derive(Debug, Clone)]
pub struct Entry {
    pub n: u64,
    pub operation: Operation,
    pub id: u64,
    pub at: u64,
    /// The fingerprint of the message behind the change; empty for a change made by hand.
    pub message: String,
    /// The whole note as it was; `None` for an `add`.
    pub previous: Option<Note>,
}

impl Entry {
    const KEYS: [&str; 6] = ["n", "do", "id", "at", "message", "prev"];

    fn read(value: &Value) -> Option<Entry> {
        let number = |key| value.get(key)?.as_number();
        if !has_each_once(value, &Self::KEYS) {
            return None;
        }
        let entry = Entry {
            n: number("n")?,
            operation: Operation::named(value.get("do")?.as_str()?)?,
            id: number("id")?,
            at: number("at")?,
            message: value.get("message")?.as_str()?.to_owned(),
            previous: match value.get("prev")? {
                Value::Null => None,
                note => Some(Note::read(note)?),
            },
        };
        let fits = match &entry.previous {
            None => entry.operation == Operation::Add,
            Some(note) => entry.operation != Operation::Add && note.id == entry.id,
        };
        fits.then_some(entry)
    }

    fn write(&self) -> Value {
        let previous = self.previous.as_ref().map_or(Value::Null, Note::write);
        object([
            ("n", self.n.into()),
            ("do", self.operation.name().into()),
            ("id", self.id.into()),
            ("at", self.at.into()),
            ("message", self.message.as_str().into()),
            ("prev", previous),
        ])
    }

    pub fn by(&self) -> By {
        if self.message.is_empty() {
            By::User
        } else {
            By::Model
        }
    }
}

#[derive(Debug, Clone)]
pub struct State {
    pub on: bool,
    pub epoch: u64,
    pub next: u64,
    pub next_change: u64,
    /// In the order of their ids.
    pub notes: Vec<Note>,
    pub log: Vec<Entry>,
    pub forgotten: Vec<String>,
}

impl State {
    const KEYS: [&str; 8] = [
        "v",
        "on",
        "epoch",
        "next",
        "nextChange",
        "notes",
        "log",
        "forgotten",
    ];

    fn empty() -> State {
        State {
            on: true,
            epoch: 1,
            next: 1,
            next_change: 1,
            notes: Vec::new(),
            log: Vec::new(),
            forgotten: Vec::new(),
        }
    }

    /// A missing, null or empty record is a new one. Anything else must be whole: a damaged
    /// record is an error, never an empty memory that the next save would write over it.
    pub fn parse(value: Option<&Value>) -> Result<State, Reason> {
        match value {
            None | Some(Value::Null) => Ok(State::empty()),
            Some(Value::Obj(members)) if members.is_empty() => Ok(State::empty()),
            Some(value) if State::is_newer(value) => Err("newer"),
            Some(value) => State::read(value).ok_or("state"),
        }
    }

    /// A higher format, or a field this core does not know and would lose at the next save. It is
    /// looked for before anything else, so that no other fault hides it.
    fn is_newer(value: &Value) -> bool {
        match value.get("v") {
            Some(Value::Int(format)) if READS.contains(format) => {}
            Some(Value::Int(format)) => return READS.iter().all(|known| format > known),
            _ => return false,
        }
        let items = |key| value.get(key).and_then(Value::as_array).unwrap_or(&[]);
        let note = |note| has_unknown(note, &Note::KEYS);
        has_unknown(value, &State::KEYS)
            || items("notes").iter().any(note)
            || items("log").iter().any(|entry| {
                has_unknown(entry, &Entry::KEYS) || entry.get("prev").is_some_and(note)
            })
    }

    fn read(value: &Value) -> Option<State> {
        let positive = |key| value.get(key)?.as_number().filter(|number| *number > 0);
        let list = |key| value.get(key)?.as_array();
        if !READS.contains(&positive("v")?) || !has_each_once(value, &Self::KEYS) {
            return None;
        }
        let state = State {
            on: value.get("on")?.as_bool()?,
            epoch: positive("epoch")?,
            next: positive("next")?,
            next_change: positive("nextChange")?,
            notes: list("notes")?
                .iter()
                .map(Note::read)
                .collect::<Option<_>>()?,
            log: list("log")?
                .iter()
                .map(Entry::read)
                .collect::<Option<_>>()?,
            forgotten: list("forgotten")?
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect::<Option<_>>()?,
        };
        // Ids and change numbers are never used twice.
        let ordered = state.notes.windows(2).all(|pair| pair[0].id < pair[1].id)
            && state.notes.iter().all(|note| note.id < state.next)
            && state.log.windows(2).all(|pair| pair[0].n < pair[1].n)
            && state.log.iter().all(|entry| entry.n < state.next_change);
        ordered.then_some(state)
    }

    pub fn write(&self) -> Value {
        let notes = self.notes.iter().map(Note::write);
        let log = self.log.iter().map(Entry::write);
        let forgotten = self.forgotten.iter().map(|item| item.as_str().into());
        object([
            ("v", WRITES.into()),
            ("on", self.on.into()),
            ("epoch", self.epoch.into()),
            ("next", self.next.into()),
            ("nextChange", self.next_change.into()),
            ("notes", Value::Arr(notes.collect())),
            ("log", Value::Arr(log.collect())),
            ("forgotten", Value::Arr(forgotten.collect())),
        ])
    }

    /// Drop log entries that are a day old; true when there were some.
    pub fn prune(&mut self, now: u64) -> bool {
        let count = self.log.len();
        self.log.retain(|entry| now.saturating_sub(entry.at) < DAY);
        self.log.len() != count
    }

    /// When the oldest log entry is due, for the app to keep beside the record.
    pub fn purge_at(&self) -> Value {
        let oldest = self.log.iter().map(|entry| entry.at).min();
        oldest.map(|at| (at + DAY).min(MAX_NUMBER)).into()
    }

    pub fn position(&self, id: u64) -> Option<usize> {
        self.notes.iter().position(|note| note.id == id)
    }

    pub fn note(&self, id: u64) -> Option<&Note> {
        self.notes.iter().find(|note| note.id == id)
    }

    /// Put a note where its id belongs.
    pub fn insert(&mut self, note: Note) {
        let at = self.notes.partition_point(|other| other.id < note.id);
        self.notes.insert(at, note);
    }

    pub fn next_epoch(&mut self) {
        self.epoch = (self.epoch + 1).min(MAX_NUMBER);
    }

    pub fn take_number(&mut self) -> u64 {
        let number = self.next_change;
        self.next_change = (number + 1).min(MAX_NUMBER);
        number
    }

    /// Write a change to the log and give its number.
    pub fn record(
        &mut self,
        operation: Operation,
        id: u64,
        at: u64,
        message: &str,
        previous: Option<Note>,
    ) -> u64 {
        let n = self.take_number();
        self.log.push(Entry {
            n,
            operation,
            id,
            at,
            message: message.to_owned(),
            previous,
        });
        if self.log.len() > LOG_CAP {
            self.log.remove(0);
        }
        n
    }

    pub fn is_forgotten(&self, fingerprint: &str) -> bool {
        self.forgotten.iter().any(|item| item == fingerprint)
    }

    pub fn forget(&mut self, fingerprint: &str) {
        if fingerprint.is_empty() {
            return;
        }
        self.unforget(fingerprint);
        self.forgotten.push(fingerprint.to_owned());
        if self.forgotten.len() > FORGOTTEN_CAP {
            self.forgotten.remove(0);
        }
    }

    pub fn unforget(&mut self, fingerprint: &str) {
        self.forgotten.retain(|item| item != fingerprint);
    }
}

pub struct Group {
    pub id: String,
    pub about: String,
}

pub struct Person {
    pub id: String,
    pub name: String,
}

#[derive(Default)]
pub struct Rules {
    pub remember: String,
    pub skip: String,
    pub wording: String,
    pub groups: Vec<Group>,
    pub fallback: String,
}

impl Rules {
    fn parse(value: Option<&Value>) -> Result<Rules, Reason> {
        let value = match value {
            None | Some(Value::Null) => return Ok(Rules::default()),
            Some(value @ Value::Obj(_)) => value,
            Some(_) => return Err("input"),
        };
        let text = |key| optional_string(value, key).map(str::to_owned);
        let mut groups = Vec::new();
        for group in optional_list(value, "groups")? {
            groups.push(Group {
                id: string(group, "id")?.to_owned(),
                about: optional_string(group, "about")?.to_owned(),
            });
        }
        Ok(Rules {
            remember: text("remember")?,
            skip: text("skip")?,
            wording: text("wording")?,
            groups,
            fallback: text("fallback")?,
        })
    }
}

pub struct Limits {
    pub notes: usize,
    pub text: usize,
    pub block: usize,
}

impl Limits {
    pub fn parse(input: &Value) -> Result<Limits, Reason> {
        let given = match input.get("limits") {
            None | Some(Value::Null) => None,
            Some(limits @ Value::Obj(_)) => Some(limits),
            Some(_) => return Err("input"),
        };
        let limit = |key, default| match given.and_then(|limits| limits.get(key)) {
            None => Ok(default),
            Some(value) => value
                .as_number()
                .and_then(|number| usize::try_from(number).ok())
                .ok_or("input"),
        };
        Ok(Limits {
            notes: limit("notes", 200)?,
            text: limit("text", 400)?,
            block: limit("block", 6000)?,
        })
    }
}

/// What the app passes beside the record.
pub struct Settings {
    pub rules: Rules,
    pub people: Vec<Person>,
    pub limits: Limits,
}

impl Settings {
    pub fn parse(input: &Value) -> Result<Settings, Reason> {
        let mut people = Vec::new();
        for person in optional_list(input, "people")? {
            people.push(Person {
                id: string(person, "id")?.to_owned(),
                name: optional_string(person, "name")?.to_owned(),
            });
        }
        Ok(Settings {
            rules: Rules::parse(input.get("rules"))?,
            people,
            limits: Limits::parse(input)?,
        })
    }

    /// The group a note gets when this one is asked for.
    pub fn group(&self, id: &str) -> String {
        if self.rules.groups.iter().any(|group| group.id == id) {
            id.to_owned()
        } else {
            self.rules.fallback.clone()
        }
    }

    pub fn person(&self, id: &str) -> String {
        if self.people.iter().any(|person| person.id == id) {
            id.to_owned()
        } else {
            String::new()
        }
    }
}

pub fn string<'a>(value: &'a Value, key: &str) -> Result<&'a str, Reason> {
    value.get(key).and_then(Value::as_str).ok_or("input")
}

/// A missing or null string is empty.
pub fn optional_string<'a>(value: &'a Value, key: &str) -> Result<&'a str, Reason> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(""),
        Some(Value::Str(text)) => Ok(text),
        Some(_) => Err("input"),
    }
}

pub fn list<'a>(value: &'a Value, key: &str) -> Result<&'a [Value], Reason> {
    value.get(key).and_then(Value::as_array).ok_or("input")
}

fn optional_list<'a>(value: &'a Value, key: &str) -> Result<&'a [Value], Reason> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(_) => list(value, key),
    }
}

pub fn number(value: &Value, key: &str) -> Result<u64, Reason> {
    value.get(key).and_then(Value::as_number).ok_or("input")
}

pub fn now(input: &Value) -> Result<u64, Reason> {
    match input.get("now") {
        None => Ok(0),
        Some(value) => value.as_number().ok_or("input"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fixture::{Memory, column, error},
        json,
    };

    fn log_length(memory: &Memory) -> usize {
        column(&memory.state, "log", "n").len()
    }

    #[test]
    fn written_keys_match_the_reader() {
        fn keys(value: &Value, expected: &[&str]) {
            let Value::Obj(members) = value else {
                panic!("object expected")
            };
            let mut got: Vec<_> = members.iter().map(|(key, _)| key.as_str()).collect();
            let mut expected = expected.to_vec();
            got.sort_unstable();
            expected.sort_unstable();
            assert_eq!(got, expected);
        }
        let mut memory = Memory::new();
        memory.add("Читает стихи");
        memory.call("edit", r#""id":1,"text":"Читает книги""#);
        keys(&memory.state, &State::KEYS);
        keys(
            &memory.state.get("notes").unwrap().as_array().unwrap()[0],
            &Note::KEYS,
        );
        let log = memory.state.get("log").unwrap().as_array().unwrap();
        for entry in log {
            keys(entry, &Entry::KEYS);
        }
        keys(log[1].get("prev").unwrap(), &Note::KEYS);
    }

    /// A record with a note, a log and a note in it.
    fn full_record() -> String {
        let mut memory = Memory::new();
        memory.add("Читает стихи");
        memory.call("edit", r#""id":1,"text":"Читает книги""#);
        json::to_string(&memory.state)
    }

    #[test]
    fn no_call_goes_on_with_a_newer_record() {
        let good = full_record();
        let newer = good.replacen(r#""v":1"#, r#""v":2"#, 1);
        for (operation, fields) in [
            ("prepare", r#""message":"a""#),
            ("recall", r#""message":"a""#),
            (
                "apply",
                r#""message":"a","answer":"{\"changes\":[]}","seen":null"#,
            ),
            ("add", r#""text":"Любит кино""#),
            ("import", r#""notes":[{"text":"Любит кино"}]"#),
            ("edit", r#""id":1,"text":"Любит кино""#),
            ("remove", r#""id":1"#),
            ("drop", r#""from":["c1"]"#),
            ("clear", r#""x":0"#),
            ("undo", r#""n":[1]"#),
            ("switch", r#""on":false"#),
            ("prune", r#""x":0"#),
        ] {
            let request =
                |state: &str| format!(r#"{{"do":"{operation}","state":{state},{fields}}}"#);
            assert_eq!(error(&request(&newer)), "newer", "{operation}");
            let reply = json::parse(&crate::call(&request(&good))).unwrap();
            assert_eq!(reply.get("ok"), Some(&true.into()), "{operation}");
        }
        let seen = format!(
            r#"{{"do":"apply","message":"a","answer":"{{}}","state":{good},"seen":{newer}}}"#
        );
        assert_eq!(error(&seen), "newer");
    }

    #[test]
    fn an_unknown_field_is_newer_and_a_repeated_one_is_damage() {
        let good = full_record();
        // The first field of the record, of the note, of a log entry and of the note in it.
        for place in [
            r#"{"v":1"#,
            r#""notes":[{"id":1"#,
            r#""log":[{"n":1"#,
            r#""prev":{"id":1"#,
        ] {
            assert!(good.contains(place), "{place}");
            let with = |field: &str| {
                let bad = good.replacen(place, &format!("{place},{field}"), 1);
                error(&format!(r#"{{"do":"prune","state":{bad}}}"#))
            };
            assert_eq!(with(r#""mood":"бодрое""#), "newer", "{place}");
            // The name the place ends with, once more.
            let (_, field) = place.rsplit_once(['{', ',']).unwrap();
            assert_eq!(with(field), "state", "{place}");
        }
        // Other damage does not hide it, and without a format there is nothing to be newer than.
        for (state, code) in [
            (r#"{"v":1,"mood":"бодрое"}"#, "newer"),
            (r#"{"v":18446744073709551615}"#, "newer"),
            (r#"{"v":0,"mood":1}"#, "state"),
            (r#"{"v":1.5,"mood":1}"#, "state"),
            (r#"{"v":"2"}"#, "state"),
            (r#"{"mood":1}"#, "state"),
        ] {
            let request = format!(r#"{{"do":"prune","state":{state}}}"#);
            assert_eq!(error(&request), code, "{state}");
        }
    }

    #[test]
    fn a_new_record_starts_at_epoch_one() {
        for state in ["", r#","state":null"#, r#","state":{}"#] {
            let reply = crate::call(&format!(r#"{{"do":"prune"{state}}}"#));
            assert_eq!(
                reply,
                r#"{"ok":true,"changed":false,"state":{"v":1,"on":true,"epoch":1,"next":1,"nextChange":1,"notes":[],"log":[],"forgotten":[]},"purgeAt":null}"#
            );
        }
    }

    #[test]
    fn a_damaged_record_is_an_error() {
        let mut memory = Memory::new();
        memory.add("Читает стихи");
        memory.add("Держит сервер в кладовке");
        let good = json::to_string(&memory.state);
        for (from, to) in [
            (r#""v":1"#, r#""v":0"#),
            (r#""epoch":1"#, r#""epoch":0"#),
            (r#""nextChange":3"#, r#""nextChange":1"#),
            (r#""next":3"#, r#""next":2"#),
            (r#""id":2,"text""#, r#""id":1,"text""#),
            (r#""source":"user""#, r#""source":"robot""#),
            (r#""beforeFrom":"","#, ""),
            (r#""prev":null"#, r#""prev":{}"#),
            (r#""do":"add""#, r#""do":"remove""#),
            (r#""forgotten":[]"#, r#""forgotten":[1]"#),
        ] {
            assert!(good.contains(from), "{from}");
            let bad = good.replacen(from, to, 1);
            let request = format!(r#"{{"do":"prune","state":{bad}}}"#);
            assert_eq!(error(&request), "state", "{from}: {to}");
        }
        for state in ["[]", r#""state""#, "1", r#"{"v":1}"#] {
            let request = format!(r#"{{"do":"recall","message":"a","state":{state}}}"#);
            assert_eq!(error(&request), "state");
        }
    }

    #[test]
    fn a_log_entry_lives_one_day_to_the_millisecond() {
        let mut memory = Memory::new();
        let added = memory.add("Читает стихи");
        assert_eq!(added.get("purgeAt"), Some(&(1_000 + DAY).into()));

        memory.now = 1_000 + DAY - 1;
        let recalled = memory.call("recall", r#""message":"стихи""#);
        assert_eq!(recalled.get("stale"), Some(&false.into()));
        let pruned = memory.call("prune", "");
        assert_eq!(pruned.get("changed"), Some(&false.into()));
        assert_eq!(log_length(&memory), 1);

        // `purgeAt` has come, so the entry must go now, or the record would stay due.
        memory.now = 1_000 + DAY;
        let recalled = memory.call("recall", r#""message":"стихи""#);
        assert_eq!(recalled.get("stale"), Some(&true.into()));
        let pruned = memory.call("prune", "");
        assert_eq!(pruned.get("changed"), Some(&true.into()));
        assert_eq!(pruned.get("purgeAt"), Some(&Value::Null));
        assert_eq!(log_length(&memory), 0);
    }

    #[test]
    fn every_reply_with_a_state_drops_old_entries() {
        for (operation, fields) in [
            ("add", r#""text":"Любит кино""#),
            ("import", r#""notes":[{"text":"Любит кино"}]"#),
            ("edit", r#""id":2,"text":"Любит театр""#),
            ("remove", r#""id":2"#),
            ("drop", r#""from":[]"#),
            ("clear", ""),
            ("switch", r#""on":true"#),
            ("undo", r#""n":[1]"#),
            (
                "apply",
                r#""message":"a","answer":"{\"changes\":[]}","seen":null"#,
            ),
            ("prune", ""),
        ] {
            let mut memory = Memory::new();
            memory.add("The spare hideout is the attic");
            memory.call("remove", r#""id":1"#);
            memory.add("Читает стихи");
            memory.now += DAY;
            memory.call(operation, fields);
            let state = json::to_string(&memory.state);
            assert!(!state.contains("hideout"), "{operation}: {state}");
        }
    }

    #[test]
    fn the_log_keeps_fifty_changes_and_numbers_never_repeat() {
        let mut memory = Memory::new();
        for number in 0..60 {
            memory.add(&format!("Note number {number}"));
        }
        assert_eq!(log_length(&memory), 50);
        assert_eq!(column(&memory.state, "log", "n")[0], "11");
        memory.call("clear", "");
        let added = memory.add("Читает стихи");
        assert_eq!(column(&added, "changes", "n"), ["61"]);
        assert_eq!(column(&added, "changes", "id"), ["61"]);
    }

    #[test]
    fn only_the_latest_fingerprints_are_kept() {
        let mut state = State::empty();
        for number in 0..250 {
            state.forget(&number.to_string());
        }
        state.forget("100");
        assert_eq!(state.forgotten.len(), 200);
        assert_eq!(state.forgotten[0], "50");
        assert_eq!(state.forgotten[199], "100");
    }
}
