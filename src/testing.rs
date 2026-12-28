//! Trying it without a database and a model: a store in memory, a scripted model and a check of the
//! app's own [`Store`]. The rules are the real ones.
#![warn(missing_docs)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    clippy::indexing_slicing,
    clippy::string_slice
)]

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{Mutex, MutexGuard, PoisonError},
};

use crate::{CounterRow, CountsQuery, ModelReply, ModelRequest, Record, Store, StoreError};

mod check;

pub use check::check_store;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps records and counters in memory.
#[derive(Debug, Default)]
pub struct MemoryStore {
    data: Mutex<Data>,
}

#[derive(Debug, Default)]
struct Data {
    records: HashMap<String, (Record, Option<u64>)>,
    /// By day and person.
    rows: BTreeMap<(String, String), BTreeMap<String, u64>>,
    /// Never used again, so that a record made anew is not taken for the old one.
    revision: i64,
}

impl MemoryStore {
    /// An empty store.
    pub fn new() -> MemoryStore {
        MemoryStore::default()
    }
}

impl Store for MemoryStore {
    fn load(&self, user: &str) -> Result<Option<Record>, StoreError> {
        let data = lock(&self.data);
        Ok(data.records.get(user).map(|(record, _)| record.clone()))
    }

    fn save(
        &self,
        user: &str,
        text: &str,
        rev: Option<i64>,
        purge_at: Option<u64>,
    ) -> Result<bool, StoreError> {
        let mut data = lock(&self.data);
        if data.records.get(user).map(|(record, _)| record.rev) != rev {
            return Ok(false);
        }
        data.revision += 1;
        let record = Record {
            data: text.to_owned(),
            rev: data.revision,
        };
        data.records.insert(user.to_owned(), (record, purge_at));
        Ok(true)
    }

    fn due(&self, now: u64, limit: usize) -> Result<Vec<String>, StoreError> {
        let data = lock(&self.data);
        let mut due: Vec<_> = data
            .records
            .iter()
            .filter_map(|(user, (_, at))| Some((at.filter(|at| *at <= now)?, user)))
            .collect();
        due.sort_unstable();
        let users = due.into_iter().take(limit);
        Ok(users.map(|(_, user)| user.clone()).collect())
    }

    fn count(&self, user: &str, day: &str, counters: &[(String, u64)]) -> Result<(), StoreError> {
        let mut data = lock(&self.data);
        let row = data.rows.entry((day.to_owned(), user.to_owned()));
        let row = row.or_default();
        for (name, value) in counters {
            let sum = row.entry(name.clone()).or_default();
            *sum = sum.saturating_add(*value);
        }
        Ok(())
    }

    fn counts(&self, query: &CountsQuery) -> Result<Vec<CounterRow>, StoreError> {
        let data = lock(&self.data);
        let rows = data.rows.iter().filter(|((day, user), _)| {
            query.user.as_ref().is_none_or(|wanted| wanted == user)
                && (&query.from..=&query.to).contains(&day)
        });
        let rows = rows.map(|((day, user), counters)| CounterRow {
            user: user.clone(),
            day: day.clone(),
            counters: counters.clone().into_iter().collect(),
        });
        Ok(rows.collect())
    }

    fn forget(&self, user: &str) -> Result<(), StoreError> {
        let mut data = lock(&self.data);
        data.records.remove(user);
        data.rows.retain(|(_, other), _| other != user);
        Ok(())
    }
}

/// Gives the replies it was told to, in order; after the last one it finds nothing new.
#[derive(Debug, Default)]
pub struct ScriptedModel {
    script: Mutex<Script>,
}

#[derive(Debug, Default)]
struct Script {
    replies: VecDeque<ModelReply>,
    requests: Vec<ModelRequest>,
}

impl ScriptedModel {
    /// A model with these replies.
    pub fn new<R: Into<ModelReply>>(replies: impl IntoIterator<Item = R>) -> ScriptedModel {
        ScriptedModel {
            script: Mutex::new(Script {
                replies: replies.into_iter().map(Into::into).collect(),
                requests: Vec::new(),
            }),
        }
    }

    /// Takes the next reply.
    pub fn ask(&self, request: &ModelRequest) -> ModelReply {
        let mut script = lock(&self.script);
        script.requests.push(request.clone());
        let reply = script.replies.pop_front();
        reply.unwrap_or_else(|| r#"{"said":[],"changes":[]}"#.into())
    }

    /// What it was asked so far: the first request got the first reply.
    pub fn requests(&self) -> Vec<ModelRequest> {
        lock(&self.script).requests.clone()
    }
}
