//! The statistics of one person, ready to draw. Numbers and dates, and the person's own notes.

use std::{cmp::Reverse, collections::BTreeMap};

use super::{Code, CounterRow, CountsQuery, Error, Note, UserMemory, counters::FAILED, days::Day};

/// The longest period by day, in days.
const LONGEST_BY_DAY: i64 = 400;
/// How many changed notes are shown.
const LATEST_CHANGED: usize = 10;

/// The step of a series.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Step {
    /// A point for every day; 400 days at most.
    #[default]
    Day,
    /// A point for every month.
    Month,
}

/// The days `from` to `to`, both included, written YYYY-MM-DD.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Period {
    /// The first day.
    pub from: String,
    /// The last day.
    pub to: String,
    /// One point of the series.
    pub by: Step,
}

/// The counters of a period.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Totals {
    /// Calls of `recall`.
    pub answers: u64,
    /// Those that gave a note.
    pub with_memory: u64,
    /// Notes the model added.
    pub added: u64,
    /// Notes the model replaced.
    pub replaced: u64,
    /// Notes the model removed.
    pub removed: u64,
    /// What was undone of the model's changes.
    pub undone: u64,
    /// Changes by hand.
    pub edited: u64,
    /// Tokens the model was given.
    pub tokens_in: u64,
    /// Tokens the model wrote.
    pub tokens_out: u64,
    /// The time of all recalls, in milliseconds.
    pub recall_ms: u64,
    /// The time of all learns, the model's included, in milliseconds.
    pub learn_ms: u64,
    /// Messages to learn from.
    pub learns: u64,
    /// How often memory was switched on.
    pub turned_on: u64,
    /// How often it was switched off.
    pub turned_off: u64,
    /// Failures by their code. Every code of the whole summary is in each of its parts.
    pub failed: BTreeMap<String, u64>,
}

/// One point of a series.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Point {
    /// The day, YYYY-MM-DD, or the month, YYYY-MM.
    pub key: String,
    /// Its counters.
    pub totals: Totals,
}

/// How many notes there are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct NotesSummary {
    /// All of them.
    pub total: usize,
    /// By the id of the group.
    pub groups: BTreeMap<String, usize>,
}

/// The statistics of one person.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PersonStats {
    /// The first day.
    pub from: String,
    /// The last day.
    pub to: String,
    /// One point of the series.
    pub by: Step,
    /// The period.
    pub totals: Totals,
    /// The period of as many days just before it.
    pub previous: Totals,
    /// A point for every day or month, with zeros where nothing happened.
    pub series: Vec<Point>,
    /// The notes there are now.
    pub notes: NotesSummary,
    /// The latest ten notes that say something else than before.
    pub changed: Vec<Note>,
}

impl Totals {
    fn counter(&mut self, name: &str) -> Option<&mut u64> {
        Some(match name {
            "answers" => &mut self.answers,
            "withMemory" => &mut self.with_memory,
            "added" => &mut self.added,
            "replaced" => &mut self.replaced,
            "removed" => &mut self.removed,
            "undone" => &mut self.undone,
            "edited" => &mut self.edited,
            "tokensIn" => &mut self.tokens_in,
            "tokensOut" => &mut self.tokens_out,
            "recallMs" => &mut self.recall_ms,
            "learnMs" => &mut self.learn_ms,
            "learns" => &mut self.learns,
            "turnedOn" => &mut self.turned_on,
            "turnedOff" => &mut self.turned_off,
            _ => self.failed.get_mut(name.strip_prefix(FAILED)?)?,
        })
    }

    /// A counter that a later version wrote is left out.
    fn add(&mut self, row: &CounterRow) {
        for (name, value) in &row.counters {
            if let Some(sum) = self.counter(name) {
                *sum = sum.saturating_add(*value);
            }
        }
    }
}

/// No totals, with a zero for every failure of these rows.
fn zeros<'a>(rows: impl Iterator<Item = &'a CounterRow>) -> Totals {
    let names = rows.flat_map(|row| &row.counters);
    let codes = names.filter_map(|(name, _)| name.strip_prefix(FAILED));
    Totals {
        failed: codes.map(|code| (code.to_owned(), 0)).collect(),
        ..Totals::default()
    }
}

fn read_period(period: &Period) -> Option<(Day, Day)> {
    let (from, to) = (Day::read(&period.from)?, Day::read(&period.to)?);
    let fits = period.by == Step::Month || to.0 - from.0 < LONGEST_BY_DAY;
    (from <= to && fits).then_some((from, to))
}

fn series(from: Day, to: Day, by: Step, rows: &[CounterRow], zeros: &Totals) -> Vec<Point> {
    let mut points = BTreeMap::new();
    let mut day = from;
    while day <= to {
        let (key, next) = match by {
            Step::Day => (day.to_string(), Day(day.0 + 1)),
            Step::Month => (day.month(), day.next_month()),
        };
        points.insert(key, zeros.clone());
        day = next;
    }
    for row in rows {
        let key = match by {
            Step::Day => Some(row.day.as_str()),
            Step::Month => row.day.get(..7),
        };
        if let Some(totals) = key.and_then(|key| points.get_mut(key)) {
            totals.add(row);
        }
    }
    let points = points.into_iter();
    points.map(|(key, totals)| Point { key, totals }).collect()
}

impl UserMemory {
    fn counts(&self, from: Day, to: Day) -> Result<Vec<CounterRow>, Error> {
        let query = CountsQuery {
            user: Some(self.id.clone()),
            from: from.to_string(),
            to: to.to_string(),
        };
        self.memory.inner.store.counts(&query).map_err(Error::store)
    }

    /// The numbers of the person. A period that is none is [`Code::Input`].
    pub fn stats(&self, period: &Period) -> Result<PersonStats, Error> {
        let (from, to) = read_period(period).ok_or(Code::Input)?;
        let rows = self.counts(from, to)?;
        // Nothing is before the first day that can be written.
        let earlier = if from == Day::FIRST {
            Vec::new()
        } else {
            let start = Day(from.0 - (to.0 - from.0) - 1);
            self.counts(start.max(Day::FIRST), Day(from.0 - 1))?
        };
        let zeros = zeros(rows.iter().chain(&earlier));
        let sum = |rows: &[CounterRow]| {
            let mut totals = zeros.clone();
            rows.iter().for_each(|row| totals.add(row));
            totals
        };
        let list = self.notes().list()?;
        let mut notes = NotesSummary {
            total: list.len(),
            ..NotesSummary::default()
        };
        for note in &list {
            *notes.groups.entry(note.group.clone()).or_default() += 1;
        }
        let mut changed: Vec<Note> = list;
        changed.retain(|note| note.before.is_some());
        changed.sort_by_key(|note| Reverse(note.changed));
        changed.truncate(LATEST_CHANGED);
        Ok(PersonStats {
            from: period.from.clone(),
            to: period.to.clone(),
            by: period.by,
            totals: sum(&rows),
            previous: sum(&earlier),
            series: series(from, to, period.by, &rows, &zeros),
            notes,
            changed,
        })
    }
}
