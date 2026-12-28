//! The rules of "Import": notes the app already has, taken in without the model.

use crate::{
    fixture::{Memory, column, error, quoted, reasons},
    json::{self, Value},
    text::fingerprint,
};

/// Import these items, written as JSON, and tell each result in one word: the id of a note that
/// was taken, else the reason, with the id of the note that is there for `known`.
fn import_items(memory: &mut Memory, items: &[String]) -> Vec<String> {
    let reply = memory.call("import", &format!(r#""notes":[{}]"#, items.join(",")));
    let results = reply.get("results").and_then(Value::as_array).unwrap();
    results
        .iter()
        .map(|result| {
            let id = result.get("id").and_then(Value::as_number);
            match (result.get("reason").and_then(Value::as_str), id) {
                (None, Some(id)) => id.to_string(),
                (Some(reason), Some(id)) => format!("{reason}:{id}"),
                (Some(reason), None) => reason.to_owned(),
                (None, None) => panic!("neither an id nor a reason"),
            }
        })
        .collect()
}

fn item(text: &str) -> String {
    format!(r#"{{"text":{}}}"#, quoted(text))
}

fn import(memory: &mut Memory, texts: &[&str]) -> Vec<String> {
    let items: Vec<String> = texts.iter().map(|text| item(text)).collect();
    import_items(memory, &items)
}

fn forgotten(memory: &Memory) -> Vec<String> {
    let list = memory.state.get("forgotten").and_then(Value::as_array);
    let strings = list.unwrap().iter().filter_map(Value::as_str);
    strings.map(str::to_owned).collect()
}

#[test]
fn notes_are_taken_in_their_order_as_written_by_hand() {
    let mut memory = Memory::new();
    memory.settings = r#""rules":{"groups":[{"id":"taste"},{"id":"home"}],"fallback":"taste"},
        "people":[{"id":"u7","name":"Ann"}]"#
        .to_owned();
    let items = [
        r#"{"text":"Держит  сервер\nв кладовке","group":"home","person":"u7"}"#.to_owned(),
        r#"{"text":"Любит вестерны","group":"other","person":"u9"}"#.to_owned(),
        r#"{"text":"Likes tea","group":null,"person":null}"#.to_owned(),
    ];
    assert_eq!(import_items(&mut memory, &items), ["1", "2", "3"]);
    let texts = ["Держит сервер в кладовке", "Любит вестерны", "Likes tea"];
    assert_eq!(memory.texts(), texts);
    assert_eq!(memory.notes("group"), ["home", "taste", "taste"]);
    assert_eq!(memory.notes("person"), ["u7", "", ""]);
    assert_eq!(memory.notes("source"), ["user"; 3]);
    assert_eq!(memory.notes("from"), [""; 3]);
    assert_eq!(memory.notes("quote"), [""; 3]);
    assert_eq!(memory.notes("before"), ["Some(Null)"; 3]);
    assert_eq!(memory.notes("message"), texts.map(fingerprint));
}

#[test]
fn a_refused_note_does_not_stop_the_others() {
    let mut memory = Memory::new();
    memory.settings = r#""limits":{"text":20,"notes":4}"#.to_owned();
    memory.add("Читает стихи");
    assert_eq!(import(&mut memory, &["Держит кота"]), ["2"]);
    memory.call("remove", r#""id":2"#);
    let items = [
        item("Один"),
        "7".to_owned(),
        "null".to_owned(),
        r#"["Два"]"#.to_owned(),
        r#"{"group":"taste"}"#.to_owned(),
        r#"{"text":5,"created":-1}"#.to_owned(),
        r#"{"text":"Два","group":1}"#.to_owned(),
        r#"{"text":"Два","person":true}"#.to_owned(),
        r#"{"text":"","created":"вчера"}"#.to_owned(),
        item(" \n "),
        item("Очень длинная заметка о погоде"),
        item("password 1234"),
        item("читает СТИХИ!"),
        item("Держит кота"),
        item("Два"),
        item("Три"),
        item("Четыре"),
        item("один."),
    ];
    let expected = [
        "3",
        "shape",
        "shape",
        "shape",
        "shape",
        "shape",
        "shape",
        "shape",
        "date",
        "text",
        "long",
        "secret",
        "known:1",
        "forgotten",
        "4",
        "5",
        "full",
        "known:3",
    ];
    assert_eq!(import_items(&mut memory, &items), expected);
    assert_eq!(memory.texts(), ["Читает стихи", "Один", "Два", "Три"]);
}

#[test]
fn over_the_limit_of_notes_the_first_ones_are_taken() {
    let mut memory = Memory::new();
    memory.settings = r#""limits":{"notes":2}"#.to_owned();
    let results = import(&mut memory, &["Один", "Два", "Три", "Четыре", "два"]);
    assert_eq!(results, ["1", "2", "full", "full", "known:2"]);
    assert_eq!(memory.texts(), ["Один", "Два"]);
}

#[test]
fn one_import_takes_two_hundred_notes_at_most() {
    let mut memory = Memory::new();
    let items: Vec<String> = (0..201).map(|n| item(&format!("Заметка {n}"))).collect();
    let reply = memory.call("import", &format!(r#""notes":[{}]"#, items.join(",")));
    assert_eq!(reply.get("error"), Some(&"input".into()));
    assert!(memory.texts().is_empty());
    assert_eq!(import_items(&mut memory, &items[..200]).len(), 200);
    assert_eq!(memory.texts().len(), 200);
    assert!(import_items(&mut memory, &[]).is_empty());

    for fields in [
        "",
        r#","notes":null"#,
        r#","notes":{}"#,
        r#","notes":"Кино""#,
        r#","notes":[],"people":1"#,
    ] {
        let request = format!(r#"{{"do":"import"{fields}}}"#);
        assert_eq!(error(&request), "input", "{fields}");
    }
}

#[test]
fn the_date_of_a_note_is_taken_or_refused_never_guessed() {
    const NOW: u64 = 10_000;
    for (created, expected) in [
        ("", Some(NOW)),
        ("null", Some(NOW)),
        ("0", Some(NOW)),
        ("1", Some(1)),
        ("9999", Some(9999)),
        ("10000", Some(NOW)),
        ("10001", Some(NOW)),
        ("9007199254740991", Some(NOW)),
        ("9007199254740992", Some(NOW)),
        ("18446744073709551615", Some(NOW)),
        ("18446744073709551616", None),
        ("-1", None),
        ("-0", None),
        ("1.5", None),
        ("1.0", None),
        ("1e3", None),
        (r#""1000""#, None),
        (r#""NaN""#, None),
        ("true", None),
        ("[]", None),
        ("{}", None),
    ] {
        let mut memory = Memory::new();
        memory.now = NOW;
        let member = match created {
            "" => String::new(),
            created => format!(r#","created":{created}"#),
        };
        let results = import_items(&mut memory, &[format!(r#"{{"text":"Кино"{member}}}"#)]);
        match expected {
            Some(at) => {
                assert_eq!(results, ["1"], "{created}");
                assert_eq!(memory.notes("created"), [at.to_string()], "{created}");
                assert_eq!(memory.notes("changed"), [at.to_string()], "{created}");
            }
            None => assert_eq!(results, ["date"], "{created}"),
        }
    }
}

#[test]
fn an_import_is_not_logged_and_starts_no_epoch() {
    let mut memory = Memory::new();
    for n in 0..60 {
        memory.add(&format!("Note number {n}"));
        memory.now += 1;
    }
    let kept = |memory: &Memory| {
        ["log", "nextChange", "epoch"].map(|key| json::to_string(memory.state.get(key).unwrap()))
    };
    let before = kept(&memory);
    let due = memory.call("prune", "").get("purgeAt").cloned();
    let reply = memory.call(
        "import",
        r#""notes":[{"text":"Один","created":5},{"text":"Два"}]"#,
    );
    assert_eq!(column(&reply, "results", "id"), ["61", "62"]);
    assert_eq!(reply.get("purgeAt"), due.as_ref());
    assert_eq!(reply.get("changes"), None);
    assert_eq!(kept(&memory), before);
    assert_eq!(column(&memory.state, "log", "n").len(), 50);
}

#[test]
fn memory_switched_off_still_takes_an_import() {
    let mut memory = Memory::new();
    memory.call("switch", r#""on":false"#);
    assert_eq!(import(&mut memory, &["Читает стихи"]), ["1"]);
    assert_eq!(memory.state.get("on"), Some(&false.into()));
}

const NOTE: &str = "Любит вестерны";
const FORGET: &str = "Забудь про вестерны.";
const REMOVE: &str = r#"{"do":"remove","id":1,"quote":"про вестерны"}"#;
const DRAMAS: &str = "Теперь я люблю драмы.";
const REPLACE: &str = r#"{"do":"replace","id":1,"text":"Любит драмы","quote":"люблю драмы"}"#;

#[test]
fn a_repeat_makes_no_second_copy() {
    type Since = fn(&mut Memory);
    let cases: [(&str, Since, &str); 9] = [
        ("left as it was", |_| {}, "known:1"),
        (
            "edited by hand",
            |memory| drop(memory.call("edit", r#""id":1,"text":"Любит кино""#)),
            "known:1",
        ),
        (
            "removed by hand",
            |memory| drop(memory.call("remove", r#""id":1"#)),
            "forgotten",
        ),
        (
            "removed in a conversation",
            |memory| drop(memory.learn(FORGET, REMOVE)),
            "forgotten",
        ),
        (
            "replaced by the model",
            |memory| drop(memory.learn(DRAMAS, REPLACE)),
            "forgotten",
        ),
        (
            "removed by hand and undone",
            |memory| {
                memory.call("remove", r#""id":1"#);
                memory.undo("1");
            },
            "known:1",
        ),
        (
            "edited and undone",
            |memory| {
                memory.call("edit", r#""id":1,"text":"Любит кино""#);
                memory.undo("1");
            },
            "known:1",
        ),
        (
            "removed by the model and undone",
            |memory| {
                memory.learn(FORGET, REMOVE);
                memory.undo("1");
            },
            "known:1",
        ),
        (
            "replaced by the model and undone",
            |memory| {
                memory.learn(DRAMAS, REPLACE);
                memory.undo("1");
            },
            "known:1",
        ),
    ];
    for (name, since, expected) in cases {
        let mut memory = Memory::new();
        assert_eq!(import(&mut memory, &[NOTE]), ["1"]);
        since(&mut memory);
        let kept = memory.texts();
        assert_eq!(
            import(&mut memory, &["любит ВЕСТЕРНЫ!"]),
            [expected],
            "{name}"
        );
        assert_eq!(memory.texts(), kept, "{name}");
    }
}

#[test]
fn an_undone_change_of_the_model_takes_the_text_out_of_the_forgotten_again() {
    for (message, change) in [(FORGET, REMOVE), (DRAMAS, REPLACE)] {
        let mut memory = Memory::new();
        import(&mut memory, &[NOTE]);
        memory.learn(message, change);
        assert_eq!(forgotten(&memory), [fingerprint(NOTE)], "{message}");
        memory.undo("1");
        assert_eq!(forgotten(&memory), [fingerprint(message)], "{message}");
        assert_eq!(memory.texts(), [NOTE]);
    }
}

#[test]
fn only_an_imported_note_is_forgotten_by_a_change_of_the_model() {
    let mut memory = Memory::new();
    memory.add(NOTE);
    memory.learn(DRAMAS, REPLACE);
    memory.learn(
        "Забудь про драмы.",
        r#"{"do":"remove","id":1,"quote":"про драмы"}"#,
    );
    assert!(memory.texts().is_empty());
    assert!(forgotten(&memory).is_empty());
}

#[test]
fn a_message_that_says_an_imported_note_is_still_heard_to_its_end() {
    let message = "Я люблю вестерны.";
    let mut memory = Memory::new();
    import(&mut memory, &[message]);
    let reply = memory.learn(
        message,
        r#"{"do":"replace","id":1,"text":"Любит вестерны","quote":"люблю вестерны"},
           {"do":"add","text":"Смотрит кино","quote":"вестерны"}"#,
    );
    assert!(reasons(&reply).is_empty(), "{:?}", reasons(&reply));
    assert_eq!(memory.texts(), ["Любит вестерны", "Смотрит кино"]);
    // Undone, the message is forgotten as that of any undone change, also when it is the text.
    memory.undo("1,2");
    assert_eq!(forgotten(&memory), [fingerprint(message)]);
    assert_eq!(import(&mut memory, &[message]), ["known:1"]);
}

#[test]
fn a_note_the_model_made_of_the_same_words_is_not_the_imported_one() {
    // The message is the text of the import, the note says something else.
    let mut memory = Memory::new();
    let message = "Я люблю вестерны.";
    let films = r#"{"do":"add","text":"Любит кино о ковбоях","quote":"люблю вестерны"}"#;
    memory.learn(message, films);
    assert_eq!(import(&mut memory, &[message]), ["2"]);
    assert_eq!(memory.texts(), ["Любит кино о ковбоях", message]);

    // The model replaced the imported note because of a message with the very same text.
    let mut memory = Memory::new();
    import(&mut memory, &[message]);
    let cowboys =
        r#"{"do":"replace","id":1,"text":"Любит кино о ковбоях","quote":"люблю вестерны"}"#;
    memory.learn(message, cowboys);
    assert_eq!(import(&mut memory, &[message]), ["forgotten"]);
    assert_eq!(memory.texts(), ["Любит кино о ковбоях"]);
}

#[test]
fn the_same_note_twice_in_one_import_is_taken_once() {
    let mut memory = Memory::new();
    let results = import(&mut memory, &["Любит ёлки", "любит елки!", "Любит ёлки"]);
    assert_eq!(results, ["1", "known:1", "known:1"]);
    assert_eq!(memory.texts(), ["Любит ёлки"]);
}

#[test]
fn a_note_that_was_known_is_judged_anew() {
    let mut memory = Memory::new();
    memory.add(NOTE);
    assert_eq!(import(&mut memory, &[NOTE]), ["known:1"]);
    memory.call("remove", r#""id":1"#);
    assert_eq!(import(&mut memory, &[NOTE]), ["2"]);
}

#[test]
fn after_a_clear_a_repeat_brings_the_notes_back() {
    let mut memory = Memory::new();
    import(&mut memory, &["Один", "Два"]);
    memory.call("remove", r#""id":1"#);
    memory.call("clear", "");
    assert_eq!(import(&mut memory, &["Один", "Два"]), ["3", "4"]);
}

#[test]
fn a_fingerprint_is_kept_until_two_hundred_others_came() {
    let mut memory = Memory::new();
    import(&mut memory, &[NOTE]);
    memory.call("remove", r#""id":1"#);
    let other = |memory: &mut Memory, n: u64| {
        let id = import(memory, &[&format!("Заметка {n}")]).remove(0);
        memory.call("remove", &format!(r#""id":{id}"#));
    };
    for n in 0..199 {
        other(&mut memory, n);
    }
    assert_eq!(import(&mut memory, &[NOTE]), ["forgotten"]);
    other(&mut memory, 199);
    assert_eq!(import(&mut memory, &[NOTE]).len(), 1);
    assert_eq!(memory.texts(), [NOTE]);
}
