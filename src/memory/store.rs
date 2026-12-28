//! What the app gives: a place for the records and the counters.

use std::sync::Arc;

/// The stored state of one person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// An opaque string: encryption is the business of the store.
    pub data: String,
    /// Changes with every save. A record made again never has a revision that an earlier one had.
    pub rev: i64,
}

/// Asks for the counters of the days `from` to `to`, both included, written YYYY-MM-DD.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CountsQuery {
    /// `None`: everybody.
    pub user: Option<String>,
    /// The first day.
    pub from: String,
    /// The last day.
    pub to: String,
}

/// The counters of one person on one day.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CounterRow {
    /// Whose they are.
    pub user: String,
    /// Written YYYY-MM-DD.
    pub day: String,
    /// Names and values, in any order.
    pub counters: Vec<(String, u64)>,
}

/// Whatever the store of the app fails with.
pub type StoreError = Box<dyn std::error::Error + Send + Sync>;

/// Keeps the records and the counters of one app. docs/DESIGN.md has the statements for SQLite, and
/// [`testing::check_store`](crate::testing::check_store) checks an implementation.
///
/// Times are milliseconds since 1970. A store must not call the [`Memory`](crate::Memory) it serves:
/// some calls come while a lock is held.
pub trait Store: Send + Sync {
    /// Gives `None` only when there is no record. One that cannot be read or decrypted is an error.
    fn load(&self, user: &str) -> Result<Option<Record>, StoreError>;

    /// Writes the record that has the revision `rev`, `None` for a new one. Gives false, and writes
    /// nothing, when someone else wrote first. `purge_at` is kept beside the record, for `due`.
    fn save(
        &self,
        user: &str,
        data: &str,
        rev: Option<i64>,
        purge_at: Option<u64>,
    ) -> Result<bool, StoreError>;

    /// Gives at most `limit` people whose `purge_at` has come, the oldest first.
    fn due(&self, now: u64, limit: usize) -> Result<Vec<String>, StoreError>;

    /// Adds to the counters of a person's day.
    fn count(&self, user: &str, day: &str, counters: &[(String, u64)]) -> Result<(), StoreError>;

    /// Gives the rows that match.
    fn counts(&self, query: &CountsQuery) -> Result<Vec<CounterRow>, StoreError>;

    /// Removes the record and the counters of a person.
    fn forget(&self, user: &str) -> Result<(), StoreError>;
}

impl<S: Store + ?Sized> Store for Arc<S> {
    fn load(&self, user: &str) -> Result<Option<Record>, StoreError> {
        (**self).load(user)
    }

    fn save(
        &self,
        user: &str,
        data: &str,
        rev: Option<i64>,
        purge_at: Option<u64>,
    ) -> Result<bool, StoreError> {
        (**self).save(user, data, rev, purge_at)
    }

    fn due(&self, now: u64, limit: usize) -> Result<Vec<String>, StoreError> {
        (**self).due(now, limit)
    }

    fn count(&self, user: &str, day: &str, counters: &[(String, u64)]) -> Result<(), StoreError> {
        (**self).count(user, day, counters)
    }

    fn counts(&self, query: &CountsQuery) -> Result<Vec<CounterRow>, StoreError> {
        (**self).counts(query)
    }

    fn forget(&self, user: &str) -> Result<(), StoreError> {
        (**self).forget(user)
    }
}
