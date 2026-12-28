//! What an app gets when it depends on `quipu-embed`. Without arguments it checks the linked core with
//! the shared cases, with thousands of broken requests and with one round of the API: built with
//! `panic = "abort"`, it ends at the first panic. `records` and `read` serve js/compat.test.js.

use std::{
    io::{Read, stdin},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::SeqCst},
    },
};

use quipu_embed::{
    Group, LearnInput, Memory, Options, Person, Prepared, Rules, Store, StoreError, UserMemory,
    json::{self, Value},
    testing::{MemoryStore, check_store},
};

type Done = Result<(), StoreError>;

const NOW: u64 = 1_767_000_000_000;

/// A symbol that must be found: else scripts/consumer.sh looks where no names are.
#[unsafe(no_mangle)]
extern "C" fn consumer_has_names() {}

fn main() -> Done {
    std::hint::black_box(consumer_has_names as extern "C" fn())();
    match std::env::args().nth(1).as_deref() {
        None => check(),
        Some("records") => records(),
        Some("read") => read(),
        Some(other) => Err(format!("no such command: {other}").into()),
    }
}

/// Equal, whatever the order of the keys.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Obj(a), Value::Obj(b)) => {
            let has = |key: &String, value| b.iter().any(|(k, v)| k == key && same(value, v));
            a.len() == b.len() && a.iter().all(|(key, value)| has(key, value))
        }
        (Value::Arr(a), Value::Arr(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        _ => a == b,
    }
}

fn check() -> Done {
    let file = json::parse(include_str!("../../tests/cases.json")).ok_or("cases.json")?;
    let cases = file.as_array().ok_or("cases.json is no list")?;
    let mut seed = 1;
    let mut broken = 0;
    for case in cases {
        let request = json::to_string(case.get("in").ok_or("no in")?);
        let reply = json::parse(&quipu_embed::call(&request)).ok_or("a reply is no JSON")?;
        if !same(&reply, case.get("out").ok_or("no out")?) {
            return Err(format!("another reply to {request}").into());
        }
        for _ in 0..200 {
            let request = spoil(&request, &mut seed);
            let reply = json::parse(&quipu_embed::call(&request)).ok_or("a reply is no JSON")?;
            if reply.get("error").and_then(Value::as_str) == Some("core") {
                return Err(format!("a panic for {request}").into());
            }
            broken += 1;
        }
    }
    let app = App::new();
    app.learn("Ужасы не люблю", &add("Не любит ужасы", "Ужасы не люблю"))?;
    if !app.me.recall("Что посмотреть?").block.contains("ужасы") {
        return Err("the note is not recalled".into());
    }
    check_store(&MemoryStore::new())?;
    let panics = if cfg!(panic = "abort") {
        "abort"
    } else {
        "unwind"
    };
    println!(
        "{} cases, {broken} broken requests, panic = {panics}",
        cases.len()
    );
    Ok(())
}

/// The same broken requests on every run and machine.
fn spoil(request: &str, seed: &mut u64) -> String {
    const PIECES: [&str; 12] = [
        "",
        "\"",
        "{",
        "}",
        "[",
        "null",
        "-1",
        "1e999",
        "9007199254740993",
        "\\u0000",
        "ё",
        "🦔",
    ];
    let mut next = |below: usize| {
        *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (*seed >> 33) as usize % below
    };
    let mut chars: Vec<char> = request.chars().collect();
    for _ in 0..=next(3) {
        let from = next(chars.len() + 1);
        let to = (from + next(9)).min(chars.len());
        chars.splice(from..to, PIECES[next(PIECES.len())].chars());
    }
    chars.into_iter().collect()
}

struct App {
    store: Arc<MemoryStore>,
    clock: Arc<AtomicU64>,
    me: UserMemory,
}

impl App {
    fn new() -> App {
        let store = Arc::new(MemoryStore::new());
        let clock = Arc::new(AtomicU64::new(NOW));
        let time = Arc::clone(&clock);
        let group = |id: &str, about: &str| Group {
            id: id.into(),
            about: about.into(),
        };
        let options = Options {
            rules: Rules {
                groups: vec![group("taste", "films"), group("home", "things")],
                fallback: "taste".into(),
                ..Rules::default()
            },
            now: Some(Arc::new(move || time.load(SeqCst))),
            ..Options::default()
        };
        let memory = Memory::new(Arc::clone(&store), options);
        let me = memory.user("me").expect("an id");
        App { store, clock, me }
    }

    fn learn(&self, message: &str, change: &str) -> Done {
        let input = LearnInput {
            message: message.into(),
            from: "c1".into(),
            people: vec![Person {
                id: "u7".into(),
                name: "Ann".into(),
            }],
            ..LearnInput::default()
        };
        let result = match self.me.prepare_learn(input) {
            Prepared::Ask(learning) => {
                learning.apply(format!(r#"{{"said":[],"changes":[{change}]}}"#))
            }
            Prepared::Done(result) => result,
        };
        if result.changes.is_empty() {
            return Err(format!("nothing learned: {result:?}").into());
        }
        Ok(())
    }

    /// Prints the record as it is in the store.
    fn print(&self) -> Done {
        let record = self.store.load("me")?.ok_or("no record")?;
        println!(
            "{{\"now\":{},\"state\":{}}}",
            self.clock.load(SeqCst),
            record.data
        );
        self.clock.fetch_add(1, SeqCst);
        Ok(())
    }
}

fn add(text: &str, quote: &str) -> String {
    format!(r#"{{"do":"add","text":"{text}","group":"taste","person":"u7","quote":"{quote}"}}"#)
}

/// One record a line, after each way to change one.
fn records() -> Done {
    let app = App::new();
    let notes = app.me.notes();
    app.learn(
        "С Ann я смотрю комедии",
        &add("Смотрит комедии с Ann", "смотрю комедии"),
    )?;
    app.print()?;
    notes.add("Держит сервер в \"кладовке\" \\ 🏠")?;
    app.print()?;
    let replace = r#"{"do":"replace","id":1,"text":"С Ann смотрит драмы","quote":"только драмы"}"#;
    app.learn("Теперь с Ann только драмы", replace)?;
    app.print()?;
    app.me.undo(&[3])?;
    app.print()?;
    notes.edit(2, "Держит сервер", Some("home"))?;
    app.print()?;
    notes.remove(1)?;
    app.print()?;
    app.me.set_enabled(false, false)?;
    app.print()?;
    app.me.set_enabled(true, false)?;
    app.me.drop_conversations(&["c1"])?;
    app.print()?;
    notes.clear()?;
    app.print()
}

/// Reads records, one a line, and prints each as the API reads it and as it is after one more note.
fn read() -> Done {
    let mut input = String::new();
    stdin().read_to_string(&mut input)?;
    for line in input.lines() {
        let line = json::parse(line).ok_or("not JSON")?;
        let now = line.get("now").and_then(Value::as_number).ok_or("no now")?;
        let state = json::to_string(line.get("state").ok_or("no state")?);
        let app = App::new();
        app.clock.store(now, SeqCst);
        app.store.save("me", &state, None, None)?;
        println!("{}", app.me.notes().export()?.ok_or("no record")?);
        app.me.notes().add("Любит вестерны")?;
        println!("{}", app.store.load("me")?.ok_or("no record")?.data);
    }
    Ok(())
}
