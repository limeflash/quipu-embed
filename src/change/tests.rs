//! The rules of "What code checks" and of undo, one test for each.

use crate::{
    json::{self, Value},
    state::DAY,
    testing::{Memory, column, error, quoted, reasons},
};

const WESTERNS: &str = r#"{"do":"add","text":"Любит вестерны","quote":"люблю вестерны"}"#;

fn with_notes(texts: &[&str]) -> Memory {
    let mut memory = Memory::new();
    for text in texts {
        memory.add(text);
        memory.now += 1;
    }
    memory
}

fn learned(message: &str, change: &str) -> (Memory, Value) {
    let mut memory = Memory::new();
    let reply = memory.learn(message, change);
    (memory, reply)
}

fn number(memory: &Memory, key: &str) -> u64 {
    memory.state.get(key).and_then(Value::as_number).unwrap()
}

#[test]
fn a_quote_must_be_in_the_new_message() {
    let (memory, reply) = learned(
        "Я люблю вестерны.",
        r#"{"do":"add","text":"Любит кино","quote":"люблю кино"},
           {"do":"add","text":"Пустая цитата","quote":"..."}"#,
    );
    assert_eq!(reasons(&reply), ["quote", "quote"]);
    assert!(memory.texts().is_empty());
}

#[test]
fn the_stored_quote_is_the_whole_sentence() {
    let message = "Ужасы? Нет, ЁЖ, я не люблю ужасы дольше 1.5 часов. Пока";
    let (memory, _) = learned(
        message,
        r#"{"do":"add","text":"Не любит ужасы","quote":"еж я, НЕ люблю"}"#,
    );
    assert_eq!(
        memory.notes("quote"),
        ["Нет, ЁЖ, я не люблю ужасы дольше 1.5 часов."]
    );
    assert_eq!(memory.notes("from"), ["c1"]);
    assert_eq!(memory.notes("source"), ["model"]);
}

#[test]
fn a_change_names_a_note_that_the_model_saw_as_it_is() {
    let mut memory = with_notes(&["Любит вестерны"]);
    let seen = memory.state.clone();
    memory.call("edit", r#""id":1,"text":"Любит старые вестерны""#);
    memory.add("Читает стихи");
    let reply = memory.learn_seen(
        &seen,
        "c1",
        "Больше не люблю вестерны и стихи.",
        r#"{"do":"replace","id":1,"text":"Не любит вестерны","quote":"не люблю вестерны"},
           {"do":"remove","id":2,"quote":"стихи"},
           {"do":"remove","id":9,"quote":"стихи"}"#,
    );
    assert_eq!(reasons(&reply), ["id", "id", "id"]);
    assert_eq!(memory.texts(), ["Любит старые вестерны", "Читает стихи"]);
}

#[test]
fn a_forgotten_message_adds_and_replaces_nothing() {
    let message = "Я люблю вестерны и читаю стихи.";
    let mut memory = with_notes(&["Читает прозу"]);
    memory.learn(message, WESTERNS);
    memory.undo("2");
    let again = memory.learn(
        "я люблю вестерны и читаю стихи",
        r#"{"do":"add","text":"Любит вестерны","quote":"люблю вестерны"},
           {"do":"replace","id":1,"text":"Читает стихи","quote":"читаю стихи"}"#,
    );
    assert_eq!(reasons(&again), ["forgotten", "forgotten"]);
    let asked = memory.learn(&format!("Запомни: {message}"), WESTERNS);
    assert!(
        reasons(&asked).is_empty(),
        "a new message may bring it back"
    );
}

#[test]
fn a_note_is_one_line() {
    let mut memory = Memory::new();
    memory.add("Смотрит кино\\nпо пятницам");
    let line = "Любит\r\n\t вестерны\u{0}";
    memory.call("add", &format!(r#""text":{}"#, quoted(line)));
    assert_eq!(
        memory.texts()[1],
        "Любит вестерны",
        "line breaks become one space"
    );
    memory.call(
        "edit",
        &format!(r#""id":2,"text":{}"#, quoted("Любит\nдрамы")),
    );
    assert_eq!(memory.texts()[1], "Любит драмы");
}

#[test]
fn an_empty_or_long_note_is_refused_whole() {
    let mut memory = Memory::new();
    memory.settings = r#""limits":{"text":6}"#.to_owned();
    let reply = memory.learn(
        "Читаю стихи.",
        r#"{"do":"add","text":" \n ","quote":"стихи"},
           {"do":"add","text":"Читает","quote":"стихи"},
           {"do":"add","text":"Читает стихи","quote":"стихи"}"#,
    );
    assert_eq!(reasons(&reply), ["text", "long"]);
    assert_eq!(memory.texts(), ["Читает"]);
    assert_eq!(column(&reply, "refused", "index"), ["0", "2"]);
}

#[test]
fn a_known_note_is_not_added_again() {
    let mut memory = with_notes(&["Читает стихи", "Ёлки-иголки"]);
    let reply = memory.learn(
        "Читаю стихи про елки.",
        r#"{"do":"add","text":"читает СТИХИ.","quote":"стихи"},
           {"do":"add","text":"Елки, иголки","quote":"елки"},
           {"do":"replace","id":1,"text":"елки иголки","quote":"елки"},
           {"do":"replace","id":1,"text":"Читает стихи!","quote":"стихи"}"#,
    );
    assert_eq!(reasons(&reply), ["known", "known", "known", "known"]);
    for (operation, fields) in [
        ("add", r#""text":"ЧИТАЕТ стихи""#),
        ("edit", r#""id":2,"text":"Читает стихи""#),
    ] {
        let reply = memory.call(operation, fields);
        assert_eq!(reply.get("error"), Some(&"known".into()), "{operation}");
    }
}

#[test]
fn a_secret_is_refused_from_the_model_and_from_the_person() {
    let mut memory = with_notes(&["Держит сервер в кладовке"]);
    let reply = memory.learn(
        "Пароль от сервера qwerty123. Ещё я читаю стихи, мой ключ 4821.",
        r#"{"do":"add","text":"Пароль от сервера qwerty123","quote":"сервера"},
           {"do":"replace","id":1,"text":"Ключ сервера 4821","quote":"сервера"},
           {"do":"add","text":"Читает стихи","quote":"читаю стихи"},
           {"do":"replace","id":1,"text":"Держит два сервера","quote":"сервера"}"#,
    );
    // The last two have an innocent text, but the sentence kept beside it has the secret.
    assert_eq!(reasons(&reply), ["secret", "secret", "secret", "secret"]);
    for (operation, fields) in [
        ("add", r#""text":"card 4111 1111 1111 1111""#),
        ("edit", r#""id":1,"text":"password abc123""#),
    ] {
        let reply = memory.call(operation, fields);
        assert_eq!(reply.get("error"), Some(&"secret".into()), "{operation}");
    }
    assert!(!json::to_string(&memory.state).contains("qwerty"));
}

#[test]
fn an_unknown_group_becomes_the_fallback_and_an_unknown_person_nobody() {
    let mut memory = Memory::new();
    memory.settings =
        r#""rules":{"groups":[{"id":"taste","about":"films"},{"id":"home","about":"home"}],
        "fallback":"taste"},"people":[{"id":"u7","name":"Ann"}]"#
            .to_owned();
    memory.learn(
        "Я смотрю кино, читаю стихи и держу сервер.",
        r#"{"do":"add","text":"Смотрит кино","quote":"кино","group":"home","person":"u7"},
           {"do":"add","text":"Читает стихи","quote":"стихи","group":"poetry","person":"u8"},
           {"do":"add","text":"Держит сервер","quote":"сервер"}"#,
    );
    memory.call("add", r#""text":"Пьёт чай","group":"tea""#);
    memory.call(
        "add",
        r#""text":"Играет в шахматы","answer":"{\"group\":\"home\",\"person\":\"u7\"}""#,
    );
    memory.call("add", r#""text":"Ходит пешком","answer":"{\"group\":7}""#);
    assert_eq!(
        memory.notes("group"),
        ["home", "taste", "taste", "taste", "home", "taste"]
    );
    assert_eq!(memory.notes("person"), ["u7", "", "", "", "u7", ""]);
    memory.settings.clear();
    memory.add("Без правил");
    assert_eq!(memory.notes("group").last().unwrap(), "");
}

#[test]
fn a_reply_to_sort_that_cannot_be_read_is_an_error() {
    let mut memory = Memory::new();
    let reply = memory.call("add", r#""text":"Пьёт чай","answer":"taste""#);
    assert_eq!(reply.get("error"), Some(&"answer".into()));
}

#[test]
fn over_the_limit_of_notes_is_full() {
    let mut memory = with_notes(&["Читает стихи"]);
    memory.settings = r#""limits":{"notes":1}"#.to_owned();
    let reply = memory.learn("Я люблю вестерны.", WESTERNS);
    assert_eq!(reasons(&reply), ["full"]);
    assert_eq!(
        memory.add("Смотрит кино").get("error"),
        Some(&"full".into())
    );
    let replaced = memory.learn(
        "Теперь читаю прозу.",
        r#"{"do":"replace","id":1,"text":"Читает прозу","quote":"прозу"}"#,
    );
    assert!(reasons(&replaced).is_empty());
}

#[test]
fn what_is_not_a_change_is_refused_by_shape() {
    let mut memory = with_notes(&["Читает стихи"]);
    let reply = memory.learn(
        "Читаю стихи.",
        r#"3,
           {"do":"merge","quote":"стихи"},
           {"do":"add","text":"a"},
           {"do":"add","quote":"стихи"},
           {"do":"add","text":"a","quote":"стихи","group":5},
           {"do":"remove","id":"1","quote":"стихи"},
           {"do":"remove","id":1.5,"quote":"стихи"},
           {"do":"add","text":"Пишет стихи","quote":"стихи"}"#,
    );
    let mut expected = ["shape"; 7].to_vec();
    assert_eq!(reasons(&reply), expected);
    expected.clear();
    assert_eq!(memory.texts(), ["Читает стихи", "Пишет стихи"]);
}

#[test]
fn an_answer_without_json_is_an_error() {
    for reply in ["nothing", "{\\\"said\\\":[]}", "{\\\"changes\\\":1}", "{"] {
        let request = format!(r#"{{"do":"apply","message":"a","seen":null,"answer":"{reply}"}}"#);
        assert_eq!(error(&request), "answer", "{reply}");
    }
    let request = r#"{"do":"apply","message":"a","answer":"{\"changes\":[]}"}"#;
    assert_eq!(error(request), "input", "without `seen`");
}

#[test]
fn every_clear_drop_and_switch_starts_an_epoch() {
    let mut memory = Memory::new();
    for (epoch, (operation, fields)) in [
        ("clear", ""),
        ("drop", r#""from":[]"#),
        ("switch", r#""on":true"#),
        ("switch", r#""on":false"#),
    ]
    .into_iter()
    .enumerate()
    {
        memory.call(operation, fields);
        assert_eq!(number(&memory, "epoch"), epoch as u64 + 2, "{operation}");
    }
    memory.add("Читает стихи");
    assert_eq!(number(&memory, "epoch"), 5);
}

#[test]
fn what_was_learned_from_another_epoch_is_stale() {
    let message = "Запомни: я люблю вестерны.";
    for (operation, fields) in [
        ("clear", ""),
        ("drop", r#""from":["c9"]"#),
        ("switch", r#""on":false"#),
    ] {
        let mut memory = with_notes(&["Читает стихи"]);
        let seen = memory.state.clone();
        memory.call(operation, fields);
        let notes = memory.texts();
        let reply = memory.learn_seen(
            &seen,
            "c1",
            message,
            r#"{"do":"add","text":"Любит вестерны","quote":"вестерны"},
               {"do":"remove","id":1,"quote":"вестерны"}, 7"#,
        );
        // Three proposals and the person's own sentence.
        assert_eq!(reasons(&reply), ["stale"; 4], "{operation}");
        assert_eq!(memory.texts(), notes, "{operation}");
    }
}

#[test]
fn a_missing_record_is_of_epoch_one() {
    let mut memory = Memory::new();
    let reply = memory.learn_seen(&Value::Null, "", "Я люблю вестерны.", WESTERNS);
    assert!(reasons(&reply).is_empty());
    memory.call("clear", "");
    let reply = memory.learn_seen(&Value::Null, "", "Я люблю вестерны.", WESTERNS);
    assert_eq!(reasons(&reply), ["stale"]);
}

#[test]
fn switched_off_nothing_is_learned_but_the_person_may_edit() {
    let mut memory = Memory::new();
    memory.call("switch", r#""on":false"#);
    let reply = memory.learn("Запомни: я люблю вестерны.", WESTERNS);
    assert!(reasons(&reply).is_empty());
    assert_eq!(reply.get("asked"), Some(&"remember".into()));
    assert!(memory.texts().is_empty());
    memory.add("Читает стихи");
    memory.call("edit", r#""id":1,"text":"Читает прозу""#);
    assert_eq!(memory.texts(), ["Читает прозу"]);
}

#[test]
fn a_sentence_that_asks_to_forget_adds_nothing() {
    for message in [
        "Забудь про комедии. Теперь люблю драмы",
        "Forget про комедии. Теперь люблю драмы",
    ] {
        let mut memory = with_notes(&["Любит комедии"]);
        let reply = memory.learn(
            message,
            r#"{"do":"add","text":"Не любит комедии","quote":"комедии"},
               {"do":"replace","id":1,"text":"Комедии в прошлом","quote":"комедии"},
               {"do":"add","text":"Любит драмы","quote":"люблю драмы"},
               {"do":"remove","id":1,"quote":"комедии"}"#,
        );
        assert_eq!(reasons(&reply), ["quote", "quote"], "{message}");
        assert_eq!(memory.texts(), ["Любит драмы"], "{message}");
    }
}

#[test]
fn a_quote_said_twice_counts_where_nothing_asks_to_forget_it() {
    let (memory, _) = learned(
        "Забудь про драмы. Хотя нет, драмы я люблю.",
        r#"{"do":"add","text":"Любит драмы","quote":"драмы"}"#,
    );
    assert_eq!(memory.notes("quote"), ["Хотя нет, драмы я люблю."]);
}

#[test]
fn forget_removes_nothing_by_guess() {
    let mut memory = with_notes(&["Любит комедии"]);
    let reply = memory.learn("Забудьте про комедии.", "");
    assert_eq!(reply.get("asked"), Some(&"forget".into()));
    assert!(column(&reply, "changes", "id").is_empty());
    assert_eq!(memory.texts(), ["Любит комедии"]);
}

#[test]
fn remember_keeps_the_persons_own_sentence_when_the_model_does_not() {
    for (message, note) in [
        ("Запомни, что я люблю драмы!", "я люблю драмы"),
        (
            "Привет. Пожалуйста, запомните: сервер в кладовке.",
            "сервер в кладовке",
        ),
        ("Remember that I read poetry.", "I read poetry"),
        ("Please remember, I like westerns", "I like westerns"),
    ] {
        let (memory, reply) = learned(message, "");
        assert_eq!(memory.texts(), [note], "{message}");
        assert_eq!(column(&reply, "changes", "by"), ["model"]);
        assert_eq!(reply.get("asked"), Some(&"remember".into()));
    }
}

#[test]
fn the_sentence_is_kept_after_a_proposal_that_missed() {
    let (memory, reply) = learned(
        "Запомни: я люблю драмы.",
        r#"{"do":"add","text":"Любит театр","quote":"театр"}"#,
    );
    assert_eq!(reasons(&reply), ["quote"]);
    assert_eq!(memory.texts(), ["я люблю драмы"]);
}

#[test]
fn a_known_note_is_not_doubled_by_the_persons_sentence() {
    let mut memory = with_notes(&["Любит драмы"]);
    let reply = memory.learn(
        "Запомни, что я люблю драмы.",
        r#"{"do":"add","text":"любит драмы","quote":"люблю драмы"}"#,
    );
    assert_eq!(reasons(&reply), ["known"]);
    assert_eq!(memory.texts(), ["Любит драмы"]);
    // Known from another sentence: what was asked for is still missing.
    memory.learn(
        "Я люблю драмы. Запомни: сервер в кладовке.",
        r#"{"do":"add","text":"любит драмы","quote":"люблю драмы"}"#,
    );
    assert_eq!(memory.texts(), ["Любит драмы", "сервер в кладовке"]);
}

#[test]
fn the_persons_sentence_passes_the_same_checks() {
    for (message, reason) in [("Запомни: пароль abc123.", "secret"), ("Remember!", "text")]
    {
        let (memory, reply) = learned(message, "");
        assert_eq!(reasons(&reply), [reason], "{message}");
        assert_eq!(column(&reply, "refused", "index"), ["0"]);
        assert!(memory.texts().is_empty());
    }
}

#[test]
fn a_question_is_no_request() {
    for message in ["Remember that film?", "Помнишь, что я люблю?"] {
        let (memory, reply) = learned(message, "");
        assert_eq!(reply.get("asked"), Some(&Value::Null), "{message}");
        assert!(memory.texts().is_empty());
    }
}

#[test]
fn only_the_model_keeps_what_was_before() {
    let mut memory = with_notes(&["Не любит ужасы"]);
    let reply = memory.call("edit", r#""id":1,"text":"Не любит фильмы ужасов""#);
    assert_eq!(column(&reply, "changes", "before"), ["Some(Null)"]);
    assert_eq!(memory.notes("before"), ["Some(Null)"]);

    memory.learn(
        "Теперь ужасы мне нравятся.",
        r#"{"do":"replace","id":1,"text":"Любит ужасы","quote":"нравятся"}"#,
    );
    assert_eq!(memory.notes("before"), ["Не любит фильмы ужасов"]);
    assert_eq!(memory.notes("source"), ["model"]);
    // A correction by hand sets nothing, and takes nothing away.
    memory.call("edit", r#""id":1,"text":"Любит хорошие ужасы""#);
    assert_eq!(memory.notes("before"), ["Не любит фильмы ужасов"]);
}

#[test]
fn a_correction_by_hand_keeps_the_group_and_the_person() {
    let mut memory = Memory::new();
    memory.settings =
        r#""rules":{"groups":[{"id":"taste","about":"films"},{"id":"home","about":"home"}]},
        "people":[{"id":"u7","name":"Ann"}]"#
            .to_owned();
    memory.call(
        "add",
        r#""text":"С Ann комедии","group":"home","person":"u7""#,
    );
    // `edit` has no list of people, and need not be given the rules.
    memory.settings.clear();
    memory.call("edit", r#""id":1,"text":"С Ann только комедии""#);
    assert_eq!(memory.notes("person"), ["u7"]);
    assert_eq!(memory.notes("group"), ["home"]);
    memory.settings = r#""rules":{"groups":[{"id":"taste","about":"films"}]}"#.to_owned();
    memory.call(
        "edit",
        r#""id":1,"text":"С Ann только комедии","group":"taste""#,
    );
    assert_eq!(memory.notes("group"), ["taste"]);
}

#[test]
fn a_change_tells_what_was_done_and_by_whom() {
    let mut memory = with_notes(&["Читает стихи"]);
    let reply = memory.call("remove", r#""id":1"#);
    let expected = r#"[{"n":2,"do":"remove","id":1,"text":"Читает стихи","group":"","before":null,"by":"user"}]"#;
    assert_eq!(json::to_string(reply.get("changes").unwrap()), expected);
    assert_eq!(
        memory.call("edit", r#""id":1,"text":"a""#).get("error"),
        Some(&"id".into())
    );
}

#[test]
fn drop_takes_out_what_came_from_the_conversations_and_nothing_written_by_hand() {
    let mut memory = with_notes(&["Пьёт чай"]);
    let seen = memory.state.clone();
    memory.learn_seen(&seen, "c1", "Я люблю вестерны.", WESTERNS);
    let reply = memory.call("drop", r#""from":["","c9"]"#);
    assert!(column(&reply, "changes", "id").is_empty());
    assert_eq!(memory.texts(), ["Пьёт чай", "Любит вестерны"]);

    let reply = memory.call("drop", r#""from":["","c1"]"#);
    assert_eq!(column(&reply, "changes", "text"), ["Любит вестерны"]);
    assert_eq!(column(&reply, "changes", "by"), ["user"]);
    assert_eq!(column(&reply, "changes", "n"), ["3"]);
    assert_eq!(memory.texts(), ["Пьёт чай"]);
    assert_eq!(column(&memory.state, "log", "n"), ["1"]);
    assert_eq!(reasons(&memory.undo("2,3")), ["gone", "gone"]);
}

/// No trace of the dropped conversation: not in a note, not in an earlier text, not in the log.
fn assert_gone(memory: &Memory, words: &[&str]) {
    let state = json::to_string(&memory.state);
    for word in words {
        assert!(!state.contains(word), "{word} is still in {state}");
    }
}

#[test]
fn drop_takes_the_earlier_text_of_a_note_that_stays() {
    let mut memory = Memory::new();
    memory.learn_seen(&Value::Null, "old", "Я люблю вестерны.", WESTERNS);
    let seen = memory.state.clone();
    memory.learn_seen(
        &seen,
        "new",
        "Теперь люблю драмы.",
        r#"{"do":"replace","id":1,"text":"Любит драмы","quote":"драмы"}"#,
    );
    memory.call("edit", r#""id":1,"text":"Любит хорошие драмы""#);
    memory.call("drop", r#""from":["old"]"#);
    assert_eq!(memory.texts(), ["Любит хорошие драмы"]);
    assert_eq!(memory.notes("before"), ["Some(Null)"]);
    assert_eq!(memory.notes("beforeFrom"), [""]);
    assert_gone(&memory, &["вестерны", "old"]);
    // The correction by hand can still be taken back, without the dropped text.
    assert!(reasons(&memory.undo("3")).is_empty());
    assert_eq!(memory.texts(), ["Любит драмы"]);
    assert_gone(&memory, &["вестерны", "old"]);
}

#[test]
fn a_note_removed_before_drop_cannot_come_back() {
    let mut memory = Memory::new();
    memory.learn("Я люблю вестерны.", WESTERNS);
    memory.call("remove", r#""id":1"#);
    memory.call("drop", r#""from":["c1"]"#);
    assert_gone(&memory, &["вестерны"]);
    assert_eq!(reasons(&memory.undo("2")), ["gone"]);
}

#[test]
fn drop_after_the_note_moved_to_another_conversation() {
    let mut memory = Memory::new();
    memory.learn_seen(&Value::Null, "old", "Я люблю вестерны.", WESTERNS);
    let seen = memory.state.clone();
    memory.learn_seen(
        &seen,
        "new",
        "Теперь люблю драмы.",
        r#"{"do":"replace","id":1,"text":"Любит драмы","quote":"драмы"}"#,
    );
    memory.call("drop", r#""from":["new"]"#);
    assert!(memory.texts().is_empty());
    assert_gone(&memory, &["драмы", "вестерны"]);
}

#[test]
fn clear_leaves_no_notes_log_or_fingerprints() {
    let mut memory = with_notes(&["Читает стихи", "Пьёт чай"]);
    memory.call("switch", r#""on":false"#);
    memory.call("remove", r#""id":1"#);
    memory.call("clear", "");
    assert_eq!(
        json::to_string(&memory.state),
        r#"{"v":1,"on":false,"epoch":3,"next":3,"nextChange":4,"notes":[],"log":[],"forgotten":[]}"#
    );
}

#[test]
fn undo_of_an_add_by_the_model_forgets_the_message() {
    let mut memory = Memory::new();
    memory.learn("Я люблю вестерны.", WESTERNS);
    let reply = memory.undo("1");
    assert_eq!(column(&reply, "undone", "do"), ["add"]);
    assert_eq!(column(&reply, "undone", "text"), ["Любит вестерны"]);
    assert_eq!(column(&reply, "undone", "by"), ["model"]);
    assert!(memory.texts().is_empty());
    let again = memory.learn("Я люблю вестерны!", WESTERNS);
    assert_eq!(reasons(&again), ["forgotten"]);
}

#[test]
fn undo_of_a_replace_brings_the_note_back_whole() {
    let mut memory = with_notes(&["Не любит ужасы"]);
    let before = memory.state.get("notes").cloned();
    memory.learn(
        "Теперь люблю ужасы.",
        r#"{"do":"replace","id":1,"text":"Любит ужасы","quote":"люблю"}"#,
    );
    let reply = memory.undo("2");
    assert_eq!(column(&reply, "undone", "do"), ["replace"]);
    assert_eq!(column(&reply, "undone", "text"), ["Любит ужасы"]);
    assert_eq!(column(&reply, "undone", "before"), ["Не любит ужасы"]);
    assert_eq!(memory.state.get("notes").cloned(), before);
}

#[test]
fn undo_of_a_remove_by_hand_lets_the_message_in_again() {
    let mut memory = Memory::new();
    memory.learn("Я люблю вестерны.", WESTERNS);
    memory.add("Пьёт чай");
    memory.call("remove", r#""id":1"#);
    assert_eq!(forgotten(&memory), 1);
    let reply = memory.undo("3");
    assert_eq!(column(&reply, "undone", "do"), ["remove"]);
    assert_eq!(column(&reply, "undone", "by"), ["user"]);
    assert_eq!(memory.notes("id"), ["1", "2"]);
    assert_eq!(forgotten(&memory), 0);
}

#[test]
fn undo_of_a_remove_by_the_model_forgets_that_message() {
    let mut memory = with_notes(&["Любит комедии"]);
    memory.learn(
        "Забудь про комедии.",
        r#"{"do":"remove","id":1,"quote":"комедии"}"#,
    );
    let reply = memory.undo("2");
    assert_eq!(column(&reply, "undone", "by"), ["model"]);
    assert_eq!(memory.texts(), ["Любит комедии"]);
    assert_eq!(forgotten(&memory), 1);
}

fn forgotten(memory: &Memory) -> usize {
    let list = memory.state.get("forgotten").and_then(Value::as_array);
    list.unwrap().len()
}

#[test]
fn undo_by_hand_forgets_no_message() {
    let mut memory = with_notes(&["Пьёт чай"]);
    memory.call("edit", r#""id":1,"text":"Пьёт кофе""#);
    assert!(reasons(&memory.undo("1,2")).is_empty());
    assert_eq!(forgotten(&memory), 0);
}

#[test]
fn undo_of_several_goes_from_the_newest() {
    let mut memory = with_notes(&["Пьёт чай"]);
    memory.call("edit", r#""id":1,"text":"Пьёт кофе""#);
    memory.call("remove", r#""id":1"#);
    let reply = memory.undo("1,3,2,3,9");
    assert_eq!(column(&reply, "undone", "n"), ["3", "2", "1"]);
    assert_eq!(column(&reply, "refused", "n"), ["9"]);
    assert_eq!(reasons(&reply), ["gone"]);
    assert!(memory.texts().is_empty());
}

#[test]
fn an_older_change_under_a_newer_one_is_changed() {
    // All in the same millisecond: the note itself still tells.
    let mut memory = Memory::new();
    memory.add("Пьёт чай");
    memory.call("edit", r#""id":1,"text":"Пьёт кофе""#);
    memory.call("edit", r#""id":1,"text":"Пьёт какао""#);
    assert_eq!(reasons(&memory.undo("1")), ["changed"]);
    assert_eq!(reasons(&memory.undo("2")), ["changed"]);
    assert_eq!(memory.texts(), ["Пьёт какао"]);
    assert!(reasons(&memory.undo("3")).is_empty());
    assert!(reasons(&memory.undo("2")).is_empty());
    assert!(reasons(&memory.undo("1")).is_empty());
    assert!(memory.texts().is_empty());
}

#[test]
fn a_change_of_a_removed_note_is_changed() {
    let mut memory = with_notes(&["Пьёт чай"]);
    memory.call("remove", r#""id":1"#);
    assert_eq!(reasons(&memory.undo("1")), ["changed"]);
}

#[test]
fn undo_is_gone_after_a_day() {
    let mut memory = with_notes(&["Пьёт чай"]);
    memory.now += DAY;
    assert_eq!(reasons(&memory.undo("1")), ["gone"]);
    assert_eq!(memory.texts(), ["Пьёт чай"]);
}

#[test]
fn a_removed_note_needs_room_to_come_back() {
    let mut memory = with_notes(&["Пьёт чай"]);
    memory.call("remove", r#""id":1"#);
    memory.add("Пьёт кофе");
    memory.settings = r#""limits":{"notes":1}"#.to_owned();
    let reply = memory.undo("2");
    assert_eq!(reasons(&reply), ["full"]);
    assert_eq!(column(&reply, "refused", "n"), ["2"]);
    assert_eq!(memory.texts(), ["Пьёт кофе"]);
}

#[test]
fn a_replaced_note_keeps_its_place_unless_told_otherwise() {
    let mut memory = Memory::new();
    memory.settings =
        r#""rules":{"groups":[{"id":"taste","about":"films"},{"id":"company","about":"people"}],
        "fallback":"taste"},"people":[{"id":"u7","name":"Ann"}]"#
            .to_owned();
    memory.learn(
        "С Энн смотрим комедии.",
        r#"{"do":"add","text":"С Энн смотрит комедии","group":"company","person":"u7","quote":"с Энн"}"#,
    );
    memory.learn(
        "Теперь с Энн смотрим детективы.",
        r#"{"do":"replace","id":1,"text":"С Энн смотрит детективы","quote":"смотрим детективы"}"#,
    );
    assert_eq!(memory.texts(), ["С Энн смотрит детективы"]);
    assert_eq!(memory.notes("group"), ["company"]);
    assert_eq!(memory.notes("person"), ["u7"]);
}

#[test]
fn a_message_without_a_full_stop_is_not_kept_whole() {
    let message = format!("люблю вестерны {}", "и ещё раз ".repeat(100));
    let (memory, _) = learned(&message, WESTERNS);
    assert_eq!(memory.notes("quote")[0].chars().count(), 401);
}
