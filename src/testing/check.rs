//! Does a store keep the promises that `Store` makes? A mistake in its SQL loses notes in silence.

use std::{sync::Barrier, thread, time::Duration};

use super::StoreError;
use crate::{CounterRow, CountsQuery, Store};

const FIRST: &str = "check-store-1";
const SECOND: &str = "check-store-2";
const THIRD: &str = "check-store-3";
const THREADS: usize = 8;
const WRITES: usize = 10;
/// How often a thread tries again when the database is busy.
const BUSY: usize = 20;
const PAUSE: Duration = Duration::from_millis(10);
/// More than all the threads can need: somebody succeeds in every round.
const ATTEMPTS: usize = 10 * THREADS * WRITES;

/// What a check found: the words for the test of the app.
type Checked<T = ()> = Result<T, String>;

fn ensure(fine: bool, fault: &str) -> Checked {
    if fine { Ok(()) } else { Err(fault.to_owned()) }
}

fn done<T>(what: &str, result: Result<T, StoreError>) -> Checked<T> {
    result.map_err(|error| format!("{what} failed: {error}"))
}

fn load(store: &(impl Store + ?Sized), user: &str) -> Checked<Option<(String, i64)>> {
    let record = done("load", store.load(user))?;
    Ok(record.map(|record| (record.data, record.rev)))
}

/// Saves, and gives the new revision.
fn write(
    store: &(impl Store + ?Sized),
    user: &str,
    data: &str,
    rev: Option<i64>,
    purge_at: Option<u64>,
) -> Checked<i64> {
    let saved = done("save", store.save(user, data, rev, purge_at))?;
    ensure(saved, "save refused a write with the right revision")?;
    let (found, rev) = load(store, user)?.ok_or("load gives nothing after a save")?;
    ensure(found == data, "load gives another text than was saved")?;
    Ok(rev)
}

/// Checks the app's own [`Store`], for one test in the app.
///
/// **It writes into the store it is given**, and wants an empty one: a database in memory, or a file
/// made for the test. Never give it the store of a person. The error says what is wrong.
pub fn check_store(store: &(impl Store + ?Sized)) -> Result<(), String> {
    for user in [FIRST, SECOND, THIRD] {
        ensure(
            load(store, user)?.is_none(),
            "the store is not empty, or load gives a record that nobody saved",
        )?;
    }
    let all = counts(store, None, "0001-01-01", "9999-12-31")?;
    ensure(all.is_empty(), "the store is not empty: it has counters")?;
    let due = done("due", store.due(u64::MAX >> 11, 1))?;
    ensure(due.is_empty(), "the store is not empty: a record is due")?;

    let found = revisions(store)
        .and_then(|()| purges(store))
        .and_then(|()| counters(store))
        .and_then(|()| together(store));
    // Also after a fault, which is what the app must hear of first.
    let users = [FIRST, SECOND, THIRD].into_iter();
    let cleaned = users.map(|user| done("forget", store.forget(user)));
    found.and(cleaned.collect::<Vec<_>>().into_iter().collect())
}

/// A save with this revision must be refused and change nothing.
fn refuses(store: &(impl Store + ?Sized), user: &str, rev: Option<i64>, fault: &str) -> Checked {
    let before = load(store, user)?;
    let saved = done("save", store.save(user, "{\"wrong\":1}", rev, None))?;
    ensure(!saved, fault)?;
    let unchanged = load(store, user)? == before;
    ensure(unchanged, "a save that was refused changed the record")
}

fn revisions(store: &(impl Store + ?Sized)) -> Checked {
    let long = "Ёжик \"в\" тумане \\ 🦔\n\t'; --%_ ".repeat(4000);
    let missing = "save wrote a new record for a revision that nobody has";
    refuses(store, FIRST, Some(1), missing)?;
    let first = write(store, FIRST, "{\"a\":1}", None, None)?;
    let over = "save wrote a new record over one that is there";
    refuses(store, FIRST, None, over)?;
    let second = write(store, FIRST, &long, Some(first), None)?;
    ensure(first != second, "a save did not change the revision")?;
    let old = "save took a revision that is no longer the latest";
    refuses(store, FIRST, Some(first), old)?;
    refuses(store, FIRST, None, over)?;
    // The very same text is a save as well.
    let third = write(store, FIRST, &long, Some(second), None)?;
    ensure(third != second, "a save did not change the revision")?;
    write(store, SECOND, "{\"b\":1}", None, None)?;

    done("forget", store.forget(FIRST))?;
    let gone = load(store, FIRST)?.is_none();
    ensure(gone, "forget did not remove the record")?;
    let kept = load(store, SECOND)?.is_some();
    ensure(kept, "forget removed the record of another person")?;
    let before = "save took a revision from before forget";
    refuses(store, FIRST, Some(third), before)?;
    let again = write(store, FIRST, "{\"c\":1}", None, None)?;
    ensure(
        ![first, second, third].contains(&again),
        "a record made again has a revision from before forget",
    )?;
    for rev in [first, second, third] {
        refuses(store, FIRST, Some(rev), before)?;
    }
    Ok(())
}

fn purges(store: &(impl Store + ?Sized)) -> Checked {
    let purge = |user: &str, at: Option<u64>| {
        let rev = load(store, user)?.map(|(_, rev)| rev);
        write(store, user, "{\"d\":1}", rev, at).map(|_| ())
    };
    let due = |now, limit, wanted: &[&str], fault: &str| {
        let found = done("due", store.due(now, limit))?;
        ensure(found == wanted, fault)
    };
    let time = 1_800_000_000_000;
    // The order of the names, of the writes and of the times differ.
    purge(FIRST, Some(time + 2))?;
    purge(THIRD, Some(time))?;
    purge(SECOND, Some(time + 1))?;
    due(time - 1, 10, &[], "due gives a record before its time")?;
    due(
        time,
        10,
        &[THIRD],
        "due does not give a record whose time is now",
    )?;
    let order = "due does not give the oldest first";
    due(time + 9, 10, &[THIRD, SECOND, FIRST], order)?;
    let limit = "due does not give the oldest ones within its limit";
    due(time + 9, 2, &[THIRD, SECOND], limit)?;
    let saved = done("save", store.save(THIRD, "{}", None, Some(time + 5)))?;
    let refused = "a save that was refused changed when the record is due";
    ensure(!saved, "save wrote a new record over one that is there")?;
    due(time, 10, &[THIRD], refused)?;
    purge(THIRD, None)?;
    let none = "due gives a record that has no purge_at";
    due(time + 9, 10, &[SECOND, FIRST], none)
}

/// The rows in one order, so that they can be compared.
fn counts(
    store: &(impl Store + ?Sized),
    user: Option<&str>,
    from: &str,
    to: &str,
) -> Checked<Vec<CounterRow>> {
    let query = CountsQuery {
        user: user.map(str::to_owned),
        from: from.to_owned(),
        to: to.to_owned(),
    };
    let mut rows = done("counts", store.counts(&query))?;
    rows.sort_by(|a, b| (&a.user, &a.day).cmp(&(&b.user, &b.day)));
    // A row for each counter is as good as one for each day.
    rows.dedup_by(|next, row| {
        let same = (&next.user, &next.day) == (&row.user, &row.day);
        if same {
            row.counters.append(&mut next.counters);
        }
        same
    });
    for row in &mut rows {
        row.counters.sort_unstable();
    }
    Ok(rows)
}

fn row(user: &str, day: &str, counters: &[(&str, u64)]) -> CounterRow {
    let counters = counters.iter().map(|&(name, n)| (name.to_owned(), n));
    CounterRow {
        user: user.to_owned(),
        day: day.to_owned(),
        counters: counters.collect(),
    }
}

fn counters(store: &(impl Store + ?Sized)) -> Checked {
    let count = |user, day, counters: &[(&str, u64)]| {
        let row = row(user, day, counters);
        done("count", store.count(user, day, &row.counters))
    };
    let (january, february) = ("2026-01-31", "2026-02-01");
    count(
        FIRST,
        january,
        &[("answers", 1), ("learnMs", 5_000_000_000)],
    )?;
    count(FIRST, january, &[("answers", 2), ("failed_model", 1)])?;
    count(FIRST, february, &[("answers", 4)])?;
    count(SECOND, january, &[("answers", 8)])?;

    let sums: &[(&str, u64)] = &[
        ("answers", 3),
        ("failed_model", 1),
        ("learnMs", 5_000_000_000),
    ];
    let first = row(FIRST, january, sums);
    let later = row(FIRST, february, &[("answers", 4)]);
    let second = row(SECOND, january, &[("answers", 8)]);
    ensure(
        counts(store, Some(FIRST), january, january)? == [first.clone()],
        "count does not add up, or counts gives the row of another day or person",
    )?;
    ensure(
        counts(store, Some(FIRST), january, february)? == [first.clone(), later.clone()],
        "counts must include the first and the last day",
    )?;
    ensure(
        counts(store, Some(FIRST), february, february)? == [later],
        "counts gives the row of a day before the first one",
    )?;
    ensure(
        counts(store, None, january, january)? == [first, second.clone()],
        "counts without a person must give everybody",
    )?;
    done("forget", store.forget(FIRST))?;
    ensure(
        counts(store, None, "0001-01-01", "9999-12-31")? == [second],
        "forget must remove the counters of the person, and only of that one",
    )
}

/// A database that many write to at once may say that it is busy, and an app then tries again.
fn patient<T>(what: &str, mut act: impl FnMut() -> Result<T, StoreError>) -> Checked<T> {
    let mut left = BUSY;
    loop {
        match act() {
            Err(_) if left > 0 => {
                left -= 1;
                thread::sleep(PAUSE);
            }
            result => return done(what, result),
        }
    }
}

/// Many threads add to one record and one counter: nothing may be lost.
fn together(store: &(impl Store + ?Sized)) -> Checked {
    let start = Barrier::new(THREADS);
    let one = |thread: usize| {
        start.wait();
        for write in 0..WRITES {
            let mut left = ATTEMPTS;
            loop {
                ensure(
                    left > 0,
                    "save refuses again and again when many threads save at once",
                )?;
                left -= 1;
                let what = "load by many threads at once";
                let record = patient(what, || store.load(FIRST))?;
                let (data, rev) = record.map(|record| (record.data, record.rev)).unzip();
                let data = format!("{} {thread}.{write}", data.unwrap_or_default());
                let what = "save by many threads at once";
                if patient(what, || store.save(FIRST, &data, rev, None))? {
                    break;
                }
            }
            let one = [("answers".to_owned(), 1)];
            let what = "count by many threads at once";
            patient(what, || store.count(FIRST, "2026-03-01", &one))?;
        }
        Ok(())
    };
    thread::scope(|scope| {
        let threads: Vec<_> = (0..THREADS)
            .map(|thread| scope.spawn(move || one(thread)))
            .collect();
        threads.into_iter().try_for_each(|thread| {
            let end = thread.join();
            end.unwrap_or_else(|_| Err("the store panicked".to_owned()))
        })
    })?;
    let (data, _) = load(store, FIRST)?.ok_or("the record is gone after many saves")?;
    let mut words: Vec<_> = data.split_whitespace().collect();
    words.sort_unstable();
    words.dedup();
    ensure(
        words.len() == THREADS * WRITES,
        "a write was lost when many threads saved at once",
    )?;
    let rows = counts(store, Some(FIRST), "2026-03-01", "2026-03-01")?;
    let sum = rows.first().and_then(|row| row.counters.first());
    ensure(
        sum.is_some_and(|(_, sum)| *sum == (THREADS * WRITES) as u64),
        "a count was lost when many threads counted at once",
    )
}
