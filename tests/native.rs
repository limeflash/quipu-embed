//! The native API as an app uses it.

use std::{
    collections::BTreeMap,
    error::Error as _,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst},
        mpsc,
    },
    thread,
};

use quipu_embed::{
    Action, Asked, Author, Change, Code, CounterRow, CountsQuery, Group, ImportNote, Job,
    LearnInput, LearnResult, Learning, Limits, Memory, ModelReply, Options, Period, Person,
    Prepared, Record, Rules, Step, Store, StoreError, Tokens, UserMemory,
    testing::{MemoryStore, ScriptedModel, check_store},
};

const HOUR: u64 = 3_600_000;
const DAY: u64 = 24 * HOUR;
/// 2026-05-10, noon UTC.
const NOON: u64 = 1_778_414_400_000;

/// Something the person does.
type Act<T = ()> = fn(&UserMemory) -> T;
type Hook = Box<dyn FnMut(&MemoryStore) + Send>;

/// A store that counts, fails and is written to by others when a test wants it.
#[derive(Default)]
struct Spy {
    inner: MemoryStore,
    loads: AtomicUsize,
    saves: AtomicUsize,
    down: Mutex<bool>,
    /// Runs once after a load, before the caller has what was read.
    after_load: Mutex<Option<Hook>>,
    /// Runs before every save: someone else, faster.
    before_save: Mutex<Option<Hook>>,
}

impl Spy {
    fn check(&self) -> Result<(), StoreError> {
        if *self.down.lock().unwrap() {
            return Err("the disk is full of ужасы".into());
        }
        Ok(())
    }

    fn data(&self) -> Option<String> {
        self.inner.load("me").unwrap().map(|record| record.data)
    }

    fn put(&self, data: &str) {
        let rev = self.inner.load("me").unwrap().map(|record| record.rev);
        assert!(self.inner.save("me", data, rev, None).unwrap());
    }

    fn total(&self, name: &str) -> u64 {
        let query = days("0001-01-01", "9999-12-31");
        let rows = self.inner.counts(&query).unwrap();
        let counters = rows.into_iter().flat_map(|row| row.counters);
        counters
            .filter(|(key, _)| key == name)
            .map(|(_, n)| n)
            .sum()
    }
}

fn days(from: &str, to: &str) -> CountsQuery {
    let mut query = CountsQuery::default();
    (query.from, query.to) = (from.to_owned(), to.to_owned());
    query
}

impl Store for Spy {
    fn load(&self, user: &str) -> Result<Option<Record>, StoreError> {
        self.loads.fetch_add(1, SeqCst);
        self.check()?;
        let found = self.inner.load(user);
        let hook = self.after_load.lock().unwrap().take();
        if let Some(mut hook) = hook {
            hook(&self.inner);
        }
        found
    }

    fn save(
        &self,
        user: &str,
        data: &str,
        rev: Option<i64>,
        purge_at: Option<u64>,
    ) -> Result<bool, StoreError> {
        self.saves.fetch_add(1, SeqCst);
        self.check()?;
        if let Some(hook) = self.before_save.lock().unwrap().as_mut() {
            hook(&self.inner);
        }
        self.inner.save(user, data, rev, purge_at)
    }

    fn due(&self, now: u64, limit: usize) -> Result<Vec<String>, StoreError> {
        self.check()?;
        self.inner.due(now, limit)
    }

    fn count(&self, user: &str, day: &str, counters: &[(String, u64)]) -> Result<(), StoreError> {
        self.check()?;
        self.inner.count(user, day, counters)
    }

    fn counts(&self, query: &CountsQuery) -> Result<Vec<CounterRow>, StoreError> {
        self.check()?;
        self.inner.counts(query)
    }

    fn forget(&self, user: &str) -> Result<(), StoreError> {
        self.check()?;
        self.inner.forget(user)
    }
}

struct App {
    store: Arc<Spy>,
    clock: Arc<AtomicU64>,
    memory: Memory,
    me: UserMemory,
}

fn app() -> App {
    app_with(Options::default())
}

fn app_with(options: Options) -> App {
    let (store, clock) = (Arc::new(Spy::default()), Arc::new(AtomicU64::new(NOON)));
    let time = Arc::clone(&clock);
    let group = |id: &str, about: &str| Group {
        id: id.into(),
        about: about.into(),
    };
    let options = Options {
        rules: Rules {
            groups: vec![group("taste", "films"), group("other", "the rest")],
            fallback: "other".into(),
            ..Rules::default()
        },
        now: Some(Arc::new(move || time.load(SeqCst))),
        ..options
    };
    let memory = Memory::new(Arc::clone(&store), options);
    let me = memory.user("me").unwrap();
    App {
        store,
        clock,
        memory,
        me,
    }
}

fn said(message: &str) -> LearnInput {
    LearnInput {
        message: message.into(),
        from: "c1".into(),
        ..LearnInput::default()
    }
}

fn adds(text: &str) -> String {
    format!(
        r#"{{"said":[],"changes":[{{"do":"add","text":"{text}","group":"taste","person":"","quote":"{text}"}}]}}"#
    )
}

fn begin(me: &UserMemory, message: &str) -> Learning {
    match me.prepare_learn(said(message)) {
        Prepared::Ask(learning) => learning,
        Prepared::Done(result) => panic!("{result:?}"),
    }
}

/// Learns the message itself as a note.
fn learn(me: &UserMemory, message: &str) -> LearnResult {
    begin(me, message).apply(adds(message))
}

fn code(result: &LearnResult) -> Option<&Code> {
    result.error.as_ref().map(|error| error.code())
}

fn texts(me: &UserMemory) -> Vec<String> {
    let notes = me.notes().list().unwrap();
    notes.into_iter().map(|note| note.text).collect()
}

fn numbers(changes: &[Change]) -> Vec<u64> {
    changes.iter().map(|change| change.n).collect()
}

/// The error of a call that must fail.
fn why<T: std::fmt::Debug>(result: Result<T, quipu_embed::Error>) -> Code {
    result.unwrap_err().code().clone()
}

#[test]
fn a_memory_goes_between_threads() {
    fn shared<T: Clone + Send + Sync + 'static>() {}
    fn sent<T: Send + 'static>() {}
    shared::<Memory>();
    shared::<UserMemory>();
    sent::<Prepared>();
    sent::<quipu_embed::Adding>();
    sent::<quipu_embed::Error>();
}

#[test]
fn learn_recall_undo() {
    let app = app();
    let message = "Ужасы не люблю";
    let model = ScriptedModel::new([ModelReply {
        text: adds(message),
        tokens: Tokens {
            input: 70,
            output: 9,
        },
    }]);
    let learning = begin(&app.me, message);
    let reply = model.ask(learning.request());
    app.clock.fetch_add(1500, SeqCst);
    let learned = learning.apply(reply);
    assert!(learned.error.is_none() && learned.refused.is_empty());
    let change = &learned.changes[0];
    assert_eq!((change.action, change.by), (Action::Add, Author::Model));
    assert_eq!(
        (change.text.as_str(), change.group.as_str()),
        (message, "taste")
    );

    let note = &app.me.notes().list().unwrap()[0];
    assert_eq!((note.id, note.source), (change.id, Author::Model));
    assert_eq!((note.from.as_str(), note.quote.as_str()), ("c1", message));
    assert_eq!((note.created, note.before.as_ref()), (NOON + 1500, None));

    let recalled = app.me.recall("Что посмотреть?");
    assert!(recalled.error.is_none() && recalled.block.contains(message));
    assert_eq!(
        (recalled.total, recalled.used[0].text.as_str()),
        (1, message)
    );

    let undone = app.me.undo(&numbers(&learned.changes)).unwrap();
    assert_eq!((undone.undone.len(), undone.refused.len()), (1, 0));
    assert!(texts(&app.me).is_empty());
    let again = app.me.undo(&numbers(&learned.changes)).unwrap();
    assert_eq!(again.refused[0].reason, Code::Gone);
    // The message whose note was undone brings nothing back.
    let late = learn(&app.me, message);
    assert_eq!(
        (late.changes.len(), &late.refused[0].reason),
        (0, &Code::Forgotten)
    );

    for (name, value) in [
        ("learns", 2),
        ("learnMs", 1500),
        ("tokensIn", 70),
        ("tokensOut", 9),
        ("added", 1),
        ("undone", 1),
        ("answers", 1),
        ("withMemory", 1),
    ] {
        assert_eq!(app.store.total(name), value, "{name}");
    }
}

#[test]
fn the_model_is_given_the_schema_with_said_first() {
    let app = app();
    let input = LearnInput {
        people: vec![Person {
            id: "u7".into(),
            name: "Ольга".into(),
        }],
        ..said("Ольга любит вестерны")
    };
    let Prepared::Ask(learning) = app.me.prepare_learn(input) else {
        panic!("memory is on");
    };
    let request = learning.request();
    let place = |text| request.schema.find(text).unwrap();
    assert!(place("\"said\"") < place("\"changes\"") && place("u7") > 0 && place("taste") > 0);
    assert!(request.system.contains("films") && request.user.contains("Ольга любит вестерны"));
    let adding = app.me.notes().prepare_add("Любит вестерны", &[]).unwrap();
    assert!(adding.request().schema.contains("taste"));
}

#[test]
fn a_dropped_learning_leaves_nothing() {
    let app = app();
    drop(begin(&app.me, "I love westerns"));
    drop(app.me.notes().prepare_add("Loves tea", &[]).unwrap());
    assert_eq!(app.store.data(), None);
    let rows = app.store.counts(&days("0001-01-01", "9999-12-31")).unwrap();
    assert_eq!(rows, []);
}

#[test]
fn a_failed_model_is_counted() {
    let app = app();
    let tokens = Tokens {
        input: 5,
        output: 0,
    };
    for reason in [Code::Model, Code::Timeout, Code::Aborted] {
        let result = begin(&app.me, "Чай").failed(reason.clone(), tokens);
        assert_eq!(code(&result), Some(&reason));
        assert_eq!(app.store.total(&format!("failed_{reason}")), 1);
    }
    assert_eq!(
        (app.store.total("learns"), app.store.total("tokensIn")),
        (3, 15)
    );
    let result = begin(&app.me, "Чай").apply("Sorry, I cannot do that.");
    assert_eq!(code(&result), Some(&Code::Answer));
    assert_eq!(app.store.data(), None);
}

#[test]
fn an_answer_is_too_late_after_an_hour() {
    for (moved, late) in [
        (HOUR as i64, false),
        (HOUR as i64 + 1, true),
        (-(HOUR as i64) - 1, true),
    ] {
        let app = app();
        let learning = begin(&app.me, "I love westerns");
        let adding = app.me.notes().prepare_add("Loves tea", &[]).unwrap();
        let other = app.me.notes().prepare_add("Loves jam", &[]).unwrap();
        let now = NOON.checked_add_signed(moved).unwrap();
        app.clock.store(now, SeqCst);
        let learned = learning.apply(adds("I love westerns"));
        let added = adding.without_model();
        let sorted = other.apply("not JSON");
        if late {
            assert_eq!(code(&learned), Some(&Code::Timeout));
            assert_eq!((why(added), why(sorted)), (Code::Timeout, Code::Timeout));
            assert_eq!(app.store.data(), None);
        } else {
            assert_eq!(
                learned.changes.len() + added.unwrap().len() + sorted.unwrap().len(),
                3
            );
        }
    }
}

#[test]
fn what_the_person_does_wins_over_a_learn_under_way() {
    let doings: [(&str, Act); 3] = [
        ("clear", |me| me.notes().clear().unwrap()),
        ("drop", |me| {
            me.drop_conversations(&["c1"]).unwrap();
        }),
        ("off and on", |me| {
            me.set_enabled(false, false).unwrap();
            me.set_enabled(true, false).unwrap();
        }),
    ];
    for (name, act) in doings {
        for empty in [true, false] {
            let app = app();
            if !empty {
                app.me.notes().add("Loves tea").unwrap();
            }
            let learning = begin(&app.me, "I love westerns");
            act(&app.me);
            let result = learning.apply(adds("I love westerns"));
            assert!(result.changes.is_empty(), "{name}");
            assert_eq!(result.refused[0].reason, Code::Stale, "{name}");
        }
    }
}

#[test]
fn forget_ends_a_learn_under_way() {
    for (known, begun_anew) in [(true, false), (true, true), (false, false), (false, true)] {
        let app = app();
        if known {
            app.me.notes().add("Loves tea").unwrap();
        }
        let learning = begin(&app.me, "I love westerns. Remember it");
        app.me.forget().unwrap();
        if begun_anew {
            app.me.notes().add("Loves jam").unwrap();
        }
        let before = app.store.data();
        let result = learning.apply(adds("I love westerns"));
        assert!(result.changes.is_empty() && result.error.is_none());
        assert_eq!(result.asked, Some(Asked::Remember));
        assert_eq!(app.store.data(), before, "{known} {begun_anew}");
    }
    // What another person forgets ends nothing here.
    let app = app();
    let learning = begin(&app.me, "I love westerns");
    app.memory.user("другой").unwrap().forget().unwrap();
    assert_eq!(learning.apply(adds("I love westerns")).changes.len(), 1);
}

/// Every way to write, each with what it needs, begun before the person is forgotten.
fn writers(me: &UserMemory) -> Vec<(&'static str, Job)> {
    let learning = begin(me, "I love westerns");
    let adding = me.notes().prepare_add("Loves jazz", &[]).unwrap();
    let sorted = me.notes().prepare_add("Loves soup", &[]).unwrap();
    let (add, import, off) = (me.notes(), me.notes(), me.clone());
    let note = ImportNote {
        text: "Loves jam".into(),
        ..ImportNote::default()
    };
    vec![
        (
            "learn",
            Box::new(move || drop(learning.apply(adds("I love westerns")))),
        ),
        (
            "without_model",
            Box::new(move || drop(adding.without_model())),
        ),
        ("apply", Box::new(move || drop(sorted.apply("no JSON")))),
        ("add", Box::new(move || drop(add.add("Loves tea")))),
        (
            "import",
            Box::new(move || drop(import.import(&[note], &[]))),
        ),
        (
            "set_enabled",
            Box::new(move || drop(off.set_enabled(false, true))),
        ),
    ]
}

#[test]
fn nothing_comes_back_after_forget() {
    for known in [true, false] {
        for writer in 0..6 {
            for at_save in [true, false] {
                let app = app();
                if known {
                    app.me.notes().add("Old").unwrap();
                }
                let (name, write) = writers(&app.me).swap_remove(writer);
                let me = app.me.clone();
                let forgetting = Arc::new(Mutex::new(None));
                let thread = Arc::clone(&forgetting);
                let hook: Hook = Box::new(move |_| {
                    let me = me.clone();
                    let mut thread = thread.lock().unwrap();
                    if thread.is_none() {
                        let (begun, begins) = mpsc::channel();
                        *thread = Some(thread::spawn(move || {
                            begun.send(()).unwrap();
                            me.forget().unwrap();
                        }));
                        begins.recv().unwrap();
                        // Long enough to forget, if nothing makes it wait.
                        thread::sleep(std::time::Duration::from_millis(20));
                    }
                });
                let place = if at_save {
                    &app.store.before_save
                } else {
                    &app.store.after_load
                };
                *place.lock().unwrap() = Some(hook);
                write();
                forgetting.lock().unwrap().take().unwrap().join().unwrap();
                assert_eq!(app.store.data(), None, "{name} {known} {at_save}");
                let rows = app.store.counts(&days("0001-01-01", "9999-12-31")).unwrap();
                assert_eq!(rows, [], "{name} {known} {at_save}");
            }
        }
    }
}

#[test]
fn a_forget_that_failed_ends_nothing() {
    let app = app();
    let learning = begin(&app.me, "I love westerns");
    let adding = app.me.notes().prepare_add("Loves tea", &[]).unwrap();
    *app.store.down.lock().unwrap() = true;
    assert_eq!(why(app.me.forget()), Code::Store);
    assert_eq!(why(app.me.notes().clear()), Code::Store);
    *app.store.down.lock().unwrap() = false;
    assert_eq!(learning.apply(adds("I love westerns")).changes.len(), 1);
    assert_eq!(adding.without_model().unwrap().len(), 1);
}

#[test]
fn a_memory_with_other_rules_knows_what_was_forgotten() {
    let app = app();
    let rules = Rules {
        remember: "Only what they eat".into(),
        ..Rules::default()
    };
    let other = app.memory.with_rules(&rules).user("me").unwrap();
    let learning = begin(&other, "I love westerns");
    assert!(learning.request().system.contains("Only what they eat"));
    let adding = other.notes().prepare_add("Loves tea", &[]).unwrap();
    app.me.forget().unwrap();
    assert!(learning.apply(adds("I love westerns")).changes.is_empty());
    assert_eq!(why(adding.without_model()), Code::Stale);
    assert_eq!(app.store.data(), None);
}

#[test]
fn a_record_that_another_process_removed_stays_removed() {
    let app = app();
    app.me.notes().add("Old").unwrap();
    let learning = begin(&app.me, "I love westerns");
    let adding = app.me.notes().prepare_add("Loves tea", &[]).unwrap();
    app.store.inner.forget("me").unwrap();
    assert!(learning.apply(adds("I love westerns")).changes.is_empty());
    assert_eq!(why(adding.without_model()), Code::Stale);
    assert_eq!(app.store.data(), None);
}

#[test]
fn counters_do_not_come_back_after_forget() {
    let jobs = Arc::new(Mutex::new(Vec::<Job>::new()));
    let queue = Arc::clone(&jobs);
    let app = app_with(Options {
        background: Some(Arc::new(move |job| queue.lock().unwrap().push(job))),
        ..Options::default()
    });
    let learning = begin(&app.me, "Чай");
    app.me.recall("Чай");
    app.me.notes().add("Loves tea").unwrap();
    app.me.forget().unwrap();
    let _ = learning.failed(Code::Model, Tokens::default());
    let run = || jobs.lock().unwrap().drain(..).for_each(|job| job());
    run();
    let rows = || app.store.counts(&days("0001-01-01", "9999-12-31")).unwrap();
    assert_eq!(rows(), []);
    app.me.recall("Чай");
    run();
    assert_eq!(rows().len(), 1);
}

#[test]
fn the_last_moment_of_the_clock_is_a_time_too() {
    let app = app();
    for now in [
        u64::MAX,
        9_007_199_254_740_991,
        9_007_199_254_740_990 - DAY,
        0,
    ] {
        app.clock.store(now, SeqCst);
        app.me.notes().add(&format!("At {now}")).unwrap();
        assert_eq!(app.me.recall("Чай").total, texts(&app.me).len());
    }
    assert_eq!(texts(&app.me).len(), 4);
}

#[test]
fn a_learn_adds_to_what_someone_else_wrote() {
    let app = app();
    let first = begin(&app.me, "I love westerns");
    let second = begin(&app.me, "Люблю чай");
    assert_eq!(first.apply(adds("I love westerns")).changes.len(), 1);
    assert_eq!(second.apply(adds("Люблю чай")).changes.len(), 1);
    assert_eq!(texts(&app.me), ["I love westerns", "Люблю чай"]);
}

#[test]
fn a_lost_race_is_tried_three_times() {
    let app = app();
    app.me.notes().add("Loves tea").unwrap();
    let races = Arc::new(AtomicUsize::new(0));
    let left = Arc::clone(&races);
    // Saves the same text again, which changes the revision.
    *app.store.before_save.lock().unwrap() = Some(Box::new(move |inner| {
        if left
            .try_update(SeqCst, SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            let record = inner.load("me").unwrap().unwrap();
            assert!(
                inner
                    .save("me", &record.data, Some(record.rev), None)
                    .unwrap()
            );
        }
    }));
    let doings: [(&str, Act<Option<Code>>); 3] = [
        ("learn", |me| code(&learn(me, "I love westerns")).cloned()),
        ("add", |me| {
            me.notes()
                .add("Loves jam")
                .err()
                .map(|error| error.code().clone())
        }),
        ("off", |me| {
            me.set_enabled(false, false)
                .err()
                .map(|error| error.code().clone())
        }),
    ];
    for (name, act) in doings {
        for (lost, saves, outcome) in [(3, 3, Some(Code::Conflict)), (2, 3, None)] {
            races.store(lost, SeqCst);
            app.store.saves.store(0, SeqCst);
            assert_eq!(act(&app.me), outcome, "{name}");
            assert_eq!(app.store.saves.load(SeqCst), saves, "{name}");
        }
    }
    assert_eq!(
        texts(&app.me),
        ["Loves tea", "I love westerns", "Loves jam"]
    );
}

#[test]
fn nothing_is_written_over_a_bad_record() {
    let bad = [
        ("", Code::State),
        ("null", Code::State),
        ("{}", Code::State),
        ("[]", Code::State),
        ("{\"v\":1", Code::State),
        ("{\"v\":1,\"notes\":7}", Code::State),
        ("зашифровано", Code::State),
        ("{\"v\":2,\"other\":[]}", Code::Newer),
    ];
    for (data, reason) in bad {
        let app = app();
        app.store.put(data);
        let me = &app.me;
        let recalled = me.recall("Чай");
        assert_eq!(recalled.error.unwrap().code(), &reason, "{data}");
        let Prepared::Done(learned) = me.prepare_learn(said("Чай")) else {
            panic!("{data}");
        };
        assert_eq!(code(&learned), Some(&reason), "{data}");
        let failures = [
            why(me.notes().list()),
            why(me.notes().export()),
            why(me.notes().add("Чай")),
            why(me.notes().prepare_add("Чай", &[])),
            why(me.notes().edit(1, "Чай", None)),
            why(me.notes().remove(1)),
            why(me.notes().clear()),
            why(me.notes().import(&[ImportNote::default()], &[])),
            why(me.undo(&[1])),
            why(me.drop_conversations(&["c1"])),
            why(me.enabled()),
            why(me.set_enabled(true, true)),
        ];
        assert!(
            failures.iter().all(|found| *found == reason),
            "{data} {failures:?}"
        );
        assert_eq!(app.store.data().as_deref(), Some(data));
        assert_eq!(app.store.saves.load(SeqCst), 0, "{data}");
        // Only the wish to be forgotten is stronger.
        me.forget().unwrap();
        assert_eq!(app.store.data(), None);
    }
}

#[test]
fn a_store_that_fails_is_the_source_and_never_the_words() {
    let app = app();
    let learning = begin(&app.me, "Ужасы не люблю");
    *app.store.down.lock().unwrap() = true;
    let error = learning.apply(adds("Ужасы не люблю")).error.unwrap();
    assert_eq!(error.code(), &Code::Store);
    assert_eq!(error.to_string(), "quipu-embed: store");
    assert_eq!(format!("{error:?}"), "Error { code: Store, .. }");
    assert!(error.source().unwrap().to_string().contains("disk"));
    assert_eq!(app.me.recall("Чай").error.unwrap().code(), &Code::Store);
    assert_eq!(why(app.me.notes().list()), Code::Store);
    assert_eq!(why(app.me.forget()), Code::Store);
    assert_eq!(why(app.memory.purge(0)), Code::Store);
    assert_eq!(app.memory.asks("Запомни: чай"), Some(Asked::Remember));
}

#[test]
fn notes_by_hand() {
    let app = app();
    let notes = app.me.notes();
    assert_eq!(why(app.memory.user(" ")), Code::Input);
    assert_eq!(notes.export().unwrap(), None);
    let added = notes.add("Любит чай").unwrap();
    assert_eq!(
        (added[0].by, added[0].group.as_str()),
        (Author::User, "other")
    );
    let id = added[0].id;
    assert_eq!(why(notes.add("любит чай")), Code::Known);
    assert_eq!(why(notes.add("  ")), Code::Text);
    assert_eq!(why(notes.add(&"я".repeat(401))), Code::Long);
    assert_eq!(why(notes.add("password: hunter2horse")), Code::Secret);

    let edited = notes.edit(id, "Любит зелёный чай", Some("taste")).unwrap();
    assert_eq!(edited[0].group, "taste");
    assert_eq!(notes.edit(id, "Пьёт чай", None).unwrap()[0].group, "taste");
    assert_eq!(why(notes.edit(99, "Пьёт чай", None)), Code::Id);
    assert!(notes.export().unwrap().unwrap().contains("Пьёт чай"));
    assert_eq!(notes.remove(id).unwrap()[0].action, Action::Remove);
    assert_eq!(why(notes.remove(id)), Code::Id);

    notes.add("One").unwrap();
    notes.add("Two").unwrap();
    notes.clear().unwrap();
    assert!(texts(&app.me).is_empty());
    assert_eq!(app.store.total("edited"), 8);
    assert_eq!(app.store.total("added"), 0);
}

#[test]
fn the_model_finds_the_place_of_a_note_by_hand() {
    let app = app();
    let notes = app.me.notes();
    let people = [Person {
        id: "u7".into(),
        name: "Ольга".into(),
    }];
    let reply = ModelReply {
        text: r#"{"group":"taste","person":"u7"}"#.into(),
        tokens: Tokens {
            input: 3,
            output: 2,
        },
    };
    let adding = notes.prepare_add("Ольга любит вестерны", &people).unwrap();
    assert_eq!(adding.apply(reply).unwrap()[0].group, "taste");
    assert_eq!(notes.list().unwrap()[0].person, "u7");
    let unread = ModelReply {
        text: "I would say taste".into(),
        tokens: Tokens {
            input: 3,
            output: 2,
        },
    };
    let adding = notes.prepare_add("Любит чай", &people).unwrap();
    assert_eq!(adding.apply(unread).unwrap()[0].group, "other");
    let adding = notes.prepare_add("Любит джаз", &people).unwrap();
    assert_eq!(adding.without_model().unwrap()[0].group, "other");
    assert_eq!(
        (app.store.total("edited"), app.store.total("tokensIn")),
        (3, 6)
    );

    // The tokens are spent, also when the note cannot be saved.
    let adding = notes.prepare_add("Loves tea", &people).unwrap();
    notes.add("Loves tea").unwrap();
    let late = ModelReply {
        text: r#"{"group":"taste","person":""}"#.into(),
        tokens: Tokens {
            input: 3,
            output: 2,
        },
    };
    assert_eq!(why(adding.apply(late)), Code::Known);
    assert_eq!(
        (app.store.total("edited"), app.store.total("tokensIn")),
        (4, 9)
    );

    // Refused before there is a request.
    assert_eq!(
        why(notes.prepare_add("password: hunter2horse", &people)),
        Code::Secret
    );
    assert_eq!(why(notes.prepare_add("Любит чай", &people)), Code::Known);
}

#[test]
fn a_note_written_before_everything_was_erased_goes_too() {
    let doings: [Act; 3] = [
        |me| me.notes().clear().unwrap(),
        |me| me.set_enabled(true, true).unwrap(),
        |me| me.forget().unwrap(),
    ];
    for act in doings {
        let app = app();
        let notes = app.me.notes();
        let first = notes.prepare_add("Любит чай", &[]).unwrap();
        let second = notes.prepare_add("Любит джаз", &[]).unwrap();
        act(&app.me);
        assert_eq!(why(first.without_model()), Code::Stale);
        assert_eq!(
            why(second.apply(r#"{"group":"taste","person":""}"#)),
            Code::Stale
        );
        assert!(texts(&app.me).is_empty());
        // Switching memory off erases nothing, and what is written by hand is kept.
        let adding = notes.prepare_add("Любит джаз", &[]).unwrap();
        app.me.set_enabled(false, false).unwrap();
        assert_eq!(adding.without_model().unwrap().len(), 1);
    }
}

#[test]
fn import_reports_each_note() {
    let app = app();
    let note = |text: &str, created| ImportNote {
        text: text.into(),
        created,
        ..ImportNote::default()
    };
    let list = [
        note("Любит чай", Some(NOON - DAY)),
        note("", None),
        note("Любит чай", None),
        note("Любит джаз", None),
    ];
    let results = app.me.notes().import(&list, &[]).unwrap();
    let found: Vec<_> = results.iter().map(|r| (r.id, r.reason.clone())).collect();
    let known = Some(Code::Known);
    assert_eq!(
        found,
        [
            (Some(1), None),
            (None, Some(Code::Text)),
            (Some(1), known),
            (Some(2), None)
        ]
    );
    let created: Vec<_> = app.me.notes().list().unwrap();
    assert_eq!((created[0].created, created[1].created), (NOON - DAY, NOON));
    // Repeated, it takes and saves nothing.
    app.me.notes().import(&list, &[]).unwrap();
    assert_eq!(app.store.saves.load(SeqCst), 1);
    assert_eq!(
        why(app.me.notes().import(&vec![note("a", None); 201], &[])),
        Code::Input
    );
    assert_eq!(app.me.notes().import(&[], &[]).unwrap(), []);
}

#[test]
fn what_changes_nothing_saves_nothing() {
    let app = app();
    learn(&app.me, "I love westerns");
    app.store.saves.store(0, SeqCst);
    app.store.loads.store(0, SeqCst);
    app.me.undo(&[]).unwrap();
    app.me.drop_conversations(&[""; 0]).unwrap();
    assert_eq!(app.store.loads.load(SeqCst), 0);
    app.me.undo(&[77]).unwrap();
    app.me.recall("Film");
    begin(&app.me, "Hello").apply(r#"{"said":[],"changes":[]}"#);
    learn(&app.me, "I love westerns");
    assert_eq!(app.store.saves.load(SeqCst), 0);
}

#[test]
fn switched_off_the_model_is_not_asked() {
    let app = app();
    assert!(app.me.enabled().unwrap());
    learn(&app.me, "I love westerns");
    app.me.set_enabled(false, false).unwrap();
    app.me.set_enabled(false, false).unwrap();
    assert!(!app.me.enabled().unwrap());
    let Prepared::Done(result) = app.me.prepare_learn(said("Remember that I love tea")) else {
        panic!("memory is off");
    };
    assert!(result.error.is_none() && result.changes.is_empty());
    assert_eq!(result.asked, Some(Asked::Remember));
    assert_eq!(app.me.recall("Film").block, "");
    app.me.set_enabled(true, true).unwrap();
    assert!(app.me.enabled().unwrap() && texts(&app.me).is_empty());
    let counted = ["turnedOff", "turnedOn", "edited"].map(|name| app.store.total(name));
    assert_eq!(counted, [1, 1, 1]);
}

#[test]
fn drop_removes_what_a_conversation_taught() {
    let app = app();
    learn(&app.me, "I love westerns");
    app.me.notes().add("Любит чай").unwrap();
    let removed = app.me.drop_conversations(&["c1".to_owned()]).unwrap();
    assert_eq!((removed.len(), removed[0].action), (1, Action::Remove));
    assert_eq!(texts(&app.me), ["Любит чай"]);
}

#[test]
fn old_texts_are_cleaned_after_an_answer_and_by_purge() {
    let app = app();
    learn(&app.me, "I love westerns");
    app.me.notes().remove(1).unwrap();
    let kept = |app: &App| app.store.data().unwrap().contains("I love westerns");
    assert!(kept(&app));
    app.clock.fetch_add(DAY + 1, SeqCst);
    app.me.recall("Film");
    assert!(!kept(&app));

    for user in ["a", "b", "c"] {
        let user = app.memory.user(user).unwrap();
        learn(&user, "I love westerns");
        user.notes().remove(1).unwrap();
    }
    app.store.inner.save("d", "damaged", None, Some(1)).unwrap();
    app.clock.fetch_add(DAY + 1, SeqCst);
    let first = app.memory.purge(3).unwrap();
    assert_eq!((first.cleaned, first.failed, first.more), (2, 1, true));
    let second = app.memory.purge(0).unwrap();
    assert_eq!((second.cleaned, second.failed, second.more), (1, 1, false));
}

#[test]
fn with_background_nothing_is_written_before_the_answer() {
    let jobs = Arc::new(Mutex::new(Vec::<Job>::new()));
    let queue = Arc::clone(&jobs);
    let app = app_with(Options {
        background: Some(Arc::new(move |job| queue.lock().unwrap().push(job))),
        ..Options::default()
    });
    app.me.recall("Чай");
    assert_eq!(app.store.total("answers"), 0);
    // The day is that of the answer, not that of the job.
    app.clock.fetch_add(DAY, SeqCst);
    jobs.lock().unwrap().drain(..).for_each(|job| job());
    let rows = app.store.counts(&days("2026-05-10", "2026-05-10")).unwrap();
    assert_eq!(rows[0].counters, [("answers".to_owned(), 1)]);
}

#[test]
fn the_statistics_of_a_person() {
    let app = app_with(Options {
        utc_offset: Some(Arc::new(|_| 180)),
        ..Options::default()
    });
    learn(&app.me, "Ужасы не люблю");
    // 23:00 UTC of the last of May is June already, three hours to the east.
    app.clock.store(1_780_268_400_000, SeqCst);
    let replaces = r#"{"said":[],"changes":[{"do":"replace","id":1,"text":"Любит ужасы",
        "group":"taste","person":"","quote":"Полюбил ужасы"}]}"#;
    let learned = begin(&app.me, "Полюбил ужасы").apply(replaces);
    assert_eq!(learned.changes[0].before.as_deref(), Some("Ужасы не люблю"));
    let failed =
        begin(&app.me, "Чай").failed(Code::from("the words of a model"), Tokens::default());
    assert_eq!(code(&failed), Some(&Code::Model));
    let later = [
        ("somethingNew".to_owned(), 5),
        ("failed_новый".to_owned(), 1),
    ];
    app.store.count("me", "2026-06-01", &later).unwrap();

    let period = |from: &str, to: &str, by| Period {
        from: from.into(),
        to: to.into(),
        by,
    };
    let stats = app
        .me
        .stats(&period("2026-06-01", "2026-07-31", Step::Month))
        .unwrap();
    let keys: Vec<_> = stats
        .series
        .iter()
        .map(|point| point.key.as_str())
        .collect();
    assert_eq!(keys, ["2026-06", "2026-07"]);
    let replaced: Vec<_> = stats
        .series
        .iter()
        .map(|point| point.totals.replaced)
        .collect();
    assert_eq!(replaced, [1, 0]);
    assert_eq!((stats.totals.learns, stats.totals.added), (2, 0));
    assert_eq!((stats.previous.learns, stats.previous.added), (1, 1));
    let failed = |n| BTreeMap::from([("model".to_owned(), n), ("новый".to_owned(), n)]);
    assert_eq!(
        (stats.totals.failed, stats.previous.failed),
        (failed(1), failed(0))
    );
    assert_eq!((stats.notes.total, stats.notes.groups["taste"]), (1, 1));
    assert_eq!(stats.changed[0].before.as_deref(), Some("Ужасы не люблю"));

    let by_day = app
        .me
        .stats(&period("2026-05-30", "2026-06-01", Step::Day))
        .unwrap();
    let learns: Vec<_> = by_day
        .series
        .iter()
        .map(|point| point.totals.learns)
        .collect();
    assert_eq!(learns, [0, 0, 2]);
    assert!(
        app.me
            .stats(&period("2025-01-01", "2026-02-04", Step::Day))
            .is_ok()
    );
    let whole = app
        .me
        .stats(&period("0001-01-01", "9999-12-31", Step::Month))
        .unwrap();
    assert_eq!((whole.totals.learns, whole.previous.learns), (3, 0));
    for wrong in [
        period("", "", Step::Day),
        period("2026-02-30", "2026-03-01", Step::Day),
        period("2026-03-02", "2026-03-01", Step::Month),
        period("2025-01-01", "2026-02-05", Step::Day),
    ] {
        assert_eq!(why(app.me.stats(&wrong)), Code::Input, "{wrong:?}");
    }
}

#[test]
fn limits_hold() {
    let app = app_with(Options {
        limits: Limits {
            notes: 1,
            text: usize::MAX,
            ..Limits::default()
        },
        ..Options::default()
    });
    app.me.notes().add("Любит чай").unwrap();
    assert_eq!(why(app.me.notes().add("Любит джаз")), Code::Full);
}

#[test]
fn codes_keep_words_they_do_not_know() {
    for name in [
        "state",
        "newer",
        "conflict",
        "quote",
        "gone",
        "from the future",
    ] {
        assert_eq!(Code::from(name).as_str(), name);
    }
    assert_eq!(Code::from("gone"), Code::Gone);
    assert_eq!(Code::from("x"), Code::Other("x".into()));
    let version = app().memory.version();
    assert_eq!(version.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(
        (version.contract, version.reads, version.writes),
        (1, vec![1], 1)
    );
}

#[test]
fn many_threads_lose_nothing() {
    let app = app();
    thread::scope(|scope| {
        for thread in 0..6 {
            let me = &app.me;
            scope.spawn(move || {
                for note in 0..5 {
                    let message = format!("Fact {thread}.{note} about tea");
                    // Three lost races in a row are an error, and the app may try again.
                    let learned = (0..1000).any(|_| learn(me, &message).error.is_none());
                    assert!(learned, "{message}");
                    me.recall(&message);
                }
            });
        }
    });
    assert_eq!(texts(&app.me).len(), 30);
    assert_eq!(app.store.total("answers"), 30);
}

/// A small generator, so that a failure can be repeated.
fn next(seed: &mut u64) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 1) as usize
}

fn broken(text: &str, seed: &mut u64) -> String {
    let pieces = [
        "\"",
        "{",
        "}",
        "[",
        "null",
        "-1",
        "9007199254740993",
        "\\",
        "ё",
        "🦔",
        "1",
        ":",
        "",
    ];
    let mut chars: Vec<char> = text.chars().collect();
    for _ in 0..1 + next(seed) % 3 {
        let at = next(seed) % (chars.len() + 1);
        let end = (at + next(seed) % 6).min(chars.len());
        let piece = pieces[next(seed) % pieces.len()];
        chars.splice(at..end, piece.chars());
    }
    chars.into_iter().collect()
}

#[test]
fn broken_replies_and_records_are_never_a_defect() {
    let app = app();
    learn(&app.me, "Ужасы не люблю");
    app.me.notes().add("Любит чай").unwrap();
    app.me.notes().remove(2).unwrap();
    let record = app.store.data().unwrap();
    let answer = adds("I love westerns");
    let mut seed = 0x5EED;
    for round in 0..3000 {
        app.store.put(&record);
        let learned = begin(&app.me, "I love westerns").apply(broken(&answer, &mut seed));
        assert!(
            matches!(code(&learned), None | Some(Code::Answer)),
            "{round}"
        );

        app.store.put(&broken(&record, &mut seed));
        let mut errors = Vec::new();
        errors.extend(app.me.recall("Чай").error);
        errors.extend(match app.me.prepare_learn(said("I love westerns")) {
            Prepared::Ask(learning) => learning.apply(answer.as_str()).error,
            Prepared::Done(result) => result.error,
        });
        errors.extend(app.me.undo(&[1, 2, 3]).err());
        errors.extend(app.me.notes().list().err());
        for error in errors {
            assert!(
                matches!(error.code(), Code::State | Code::Newer),
                "{round} {error}"
            );
        }
    }
}

#[test]
fn a_store_that_keeps_its_promises() {
    check_store(&MemoryStore::new()).unwrap();
    check_store(&Arc::new(MemoryStore::new())).unwrap();
    let used = MemoryStore::new();
    used.count("somebody", "2026-01-01", &[("answers".into(), 1)])
        .unwrap();
    assert!(check_store(&used).unwrap_err().contains("not empty"));
}

/// One broken promise each.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    WritesOverARecord,
    TakesAnyRevision,
    RefusesButWrites,
    RefusesButMovesTheTime,
    StartsRevisionsAgain,
    KeepsTheRevision,
    CutsTheText,
    UpdatesNothing,
    DueInOrderOfNames,
    DueOverTheLimit,
    DueBeforeItsTime,
    CountsReplace,
    CountsForgetTheEnd,
    CountsBeforeTheStart,
    CountsIgnoreThePerson,
    ForgetKeepsCounters,
    ForgetKeepsTheRecord,
    LosesRaces,
}

struct Faulty {
    fault: Fault,
    inner: MemoryStore,
    revisions: Mutex<BTreeMap<String, i64>>,
}

impl Store for Faulty {
    fn load(&self, user: &str) -> Result<Option<Record>, StoreError> {
        let mut found = self.inner.load(user)?;
        if let Some(record) = &mut found {
            if self.fault == Fault::StartsRevisionsAgain {
                record.rev = self.revisions.lock().unwrap()[user];
            }
            if self.fault == Fault::KeepsTheRevision {
                record.rev = 1;
            }
        }
        Ok(found)
    }

    fn save(
        &self,
        user: &str,
        data: &str,
        rev: Option<i64>,
        purge_at: Option<u64>,
    ) -> Result<bool, StoreError> {
        let real = self.inner.load(user)?.map(|record| record.rev);
        match self.fault {
            Fault::WritesOverARecord if rev.is_none() => {
                self.inner.save(user, data, real, purge_at)
            }
            Fault::TakesAnyRevision if real.is_some() && rev.is_some() => {
                self.inner.save(user, data, real, purge_at)
            }
            Fault::RefusesButWrites if real.is_some() && rev != real => {
                self.inner.save(user, data, real, purge_at)?;
                Ok(false)
            }
            Fault::RefusesButMovesTheTime if rev != real && purge_at.is_some() => {
                self.revisions.lock().unwrap().insert("moved".into(), 1);
                Ok(false)
            }
            Fault::StartsRevisionsAgain => {
                let mut revisions = self.revisions.lock().unwrap();
                if rev != real.and(revisions.get(user).copied()) {
                    return Ok(false);
                }
                *revisions.entry(user.to_owned()).or_default() += 1;
                self.inner.save(user, data, real, purge_at)
            }
            Fault::KeepsTheRevision if rev == real.map(|_| 1) => {
                self.inner.save(user, data, real, purge_at)
            }
            Fault::CutsTheText => {
                let data: String = data.chars().take(1000).collect();
                self.inner.save(user, &data, rev, purge_at)
            }
            Fault::UpdatesNothing if rev.is_some() => Ok(rev == real),
            // What a lost race looks like, without waiting for one.
            Fault::LosesRaces if data.ends_with(".5") => Ok(true),
            _ => self.inner.save(user, data, rev, purge_at),
        }
    }

    fn due(&self, now: u64, limit: usize) -> Result<Vec<String>, StoreError> {
        match self.fault {
            Fault::DueInOrderOfNames => {
                let mut due = self.inner.due(now, limit)?;
                due.sort();
                Ok(due)
            }
            Fault::RefusesButMovesTheTime if !self.revisions.lock().unwrap().is_empty() => {
                Ok(Vec::new())
            }
            Fault::DueOverTheLimit => self.inner.due(now, usize::MAX),
            Fault::DueBeforeItsTime => self.inner.due(now + 1, limit),
            _ => self.inner.due(now, limit),
        }
    }

    fn count(&self, user: &str, day: &str, counters: &[(String, u64)]) -> Result<(), StoreError> {
        if self.fault != Fault::CountsReplace {
            return self.inner.count(user, day, counters);
        }
        let mut query = days(day, day);
        query.user = Some(user.to_owned());
        let rows = self.inner.counts(&query)?;
        let old = |name: &str| {
            let mut counters = rows.iter().flat_map(|row| &row.counters);
            counters.find(|(key, _)| key == name).map_or(0, |(_, n)| *n)
        };
        let counters = counters
            .iter()
            .map(|(name, n)| (name.clone(), n.saturating_sub(old(name))));
        self.inner.count(user, day, &counters.collect::<Vec<_>>())
    }

    fn counts(&self, query: &CountsQuery) -> Result<Vec<CounterRow>, StoreError> {
        let mut query = query.clone();
        if self.fault == Fault::CountsIgnoreThePerson {
            query.user = None;
        }
        if self.fault == Fault::CountsBeforeTheStart {
            query.from = "0001-01-01".to_owned();
        }
        let mut rows = self.inner.counts(&query)?;
        if self.fault == Fault::CountsForgetTheEnd && query.from != query.to {
            rows.retain(|row| row.day != query.to);
        }
        Ok(rows)
    }

    fn forget(&self, user: &str) -> Result<(), StoreError> {
        let record = self.inner.load(user)?;
        let rows = self.inner.counts(&days("0001-01-01", "9999-12-31"))?;
        self.inner.forget(user)?;
        match (self.fault, record) {
            (Fault::StartsRevisionsAgain, _) => {
                self.revisions.lock().unwrap().remove(user);
            }
            (Fault::ForgetKeepsTheRecord, Some(record)) => {
                self.inner.save(user, &record.data, None, None)?;
            }
            (Fault::ForgetKeepsCounters, _) => {
                for row in rows.iter().filter(|row| row.user == user) {
                    self.inner.count(user, &row.day, &row.counters)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[test]
fn a_store_that_breaks_a_promise_is_found() {
    use Fault::*;
    for (fault, words) in [
        (WritesOverARecord, "over one that is there"),
        (TakesAnyRevision, "no longer the latest"),
        (RefusesButWrites, "refused changed the record"),
        (RefusesButMovesTheTime, "changed when the record is due"),
        (StartsRevisionsAgain, "revision from before forget"),
        (KeepsTheRevision, "did not change the revision"),
        (CutsTheText, "another text"),
        (UpdatesNothing, "another text"),
        (DueInOrderOfNames, "oldest first"),
        (DueOverTheLimit, "within its limit"),
        (DueBeforeItsTime, "before its time"),
        (CountsReplace, "does not add up"),
        (CountsForgetTheEnd, "the last day"),
        (CountsBeforeTheStart, "before the first one"),
        (CountsIgnoreThePerson, "another day or person"),
        (ForgetKeepsCounters, "remove the counters"),
        (ForgetKeepsTheRecord, "did not remove the record"),
        (LosesRaces, "a write was lost"),
    ] {
        let store = Faulty {
            fault,
            inner: MemoryStore::new(),
            revisions: Mutex::default(),
        };
        let found = check_store(&store).expect_err(&format!("{fault:?}"));
        assert!(found.contains(words), "{fault:?}: {found}");
        if fault != ForgetKeepsTheRecord && fault != ForgetKeepsCounters {
            let left = days("0001-01-01", "9999-12-31");
            assert_eq!(store.inner.counts(&left).unwrap(), [], "{fault:?}");
            assert!(
                store.inner.load("check-store-1").unwrap().is_none(),
                "{fault:?}"
            );
        }
    }
}
