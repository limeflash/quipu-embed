//! The native API: storage, retries and statistics around the core, for a program in Rust. What it
//! does and why is in docs/DESIGN.md, "Native API (Rust)".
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
    collections::HashMap,
    fmt,
    sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::json::{MAX_NUMBER, Value};

mod counters;
mod days;
mod error;
mod learn;
mod notes;
mod records;
mod stats;
mod store;
mod types;

pub use error::{Code, Error};
pub use learn::{Learning, Prepared};
pub use notes::{Adding, Notes};
pub use stats::{NotesSummary, Period, PersonStats, Point, Step, Totals};
pub use store::{CounterRow, CountsQuery, Record, Store, StoreError};
pub use types::*;

use counters::Counted;
use records::{Args, Loaded, length, state_of, switched_on};

/// An answer of the model that comes later than this, in milliseconds, is not used. What the person
/// removed meanwhile is remembered for a while only: docs/DESIGN.md, "Learn in two steps".
const ANSWER_LIFE: u64 = 3_600_000;
/// Records one purge cleans when the app names no number.
const PURGE: usize = 100;

/// The memory of the people of one app, over one [`Store`]. A clone is the same memory.
#[derive(Clone)]
pub struct Memory {
    inner: Arc<Inner>,
}

struct Inner {
    store: Arc<dyn Store>,
    /// The rules and the limits as the core takes them.
    rules: Value,
    limits: Value,
    now: Option<Arc<dyn Fn() -> u64 + Send + Sync>>,
    utc_offset: Option<Arc<dyn Fn(u64) -> i32 + Send + Sync>>,
    background: Option<Background>,
    /// Held while the store saves or counts, for reading, and while it erases, for writing. A store
    /// that panics leaves it usable.
    erased: Arc<RwLock<HashMap<String, Erased>>>,
}

/// How often everything about a person was erased while this program ran. An answer of the model to
/// what was asked before that must not bring anything back, and a record that is gone cannot say so.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Erased {
    forgets: u64,
    clears: u64,
}

/// How things stood when a change in two steps began.
#[derive(Clone, Copy)]
struct Begun {
    erased: Erased,
    /// There was a record.
    known: bool,
}

impl fmt::Debug for Memory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Memory").finish_non_exhaustive()
    }
}

impl Memory {
    /// Makes a memory. Keep an `Arc` of the store to use it elsewhere too.
    pub fn new(store: impl Store + 'static, options: Options) -> Memory {
        Memory {
            inner: Arc::new(Inner {
                store: Arc::new(store),
                rules: options.rules.write(),
                limits: options.limits.write(),
                now: options.now,
                utc_offset: options.utc_offset,
                background: options.background,
                erased: Arc::default(),
            }),
        }
    }

    /// The same memory with other rules: for an app whose rules depend on the person or the place. Two
    /// made by [`new`](Memory::new) over one store do not know what the other forgot; these do.
    pub fn with_rules(&self, rules: &Rules) -> Memory {
        let inner = &self.inner;
        Memory {
            inner: Arc::new(Inner {
                store: Arc::clone(&inner.store),
                rules: rules.write(),
                limits: inner.limits.clone(),
                now: inner.now.clone(),
                utc_offset: inner.utc_offset.clone(),
                background: inner.background.clone(),
                erased: Arc::clone(&inner.erased),
            }),
        }
    }

    /// The memory of one person. An empty id is [`Code::Input`].
    pub fn user(&self, id: &str) -> Result<UserMemory, Error> {
        if id.trim().is_empty() {
            return Err(Code::Input.into());
        }
        Ok(UserMemory {
            memory: self.clone(),
            id: id.to_owned(),
        })
    }

    /// Whether the person directly asks to remember or to forget, without the model and the store.
    /// Then learn first and answer after it.
    pub fn asks(&self, message: &str) -> Option<Asked> {
        let args = vec![("message", message.into())];
        let reply = self.invoke("asks", Value::Null, args).ok()?;
        reply.get("asked").ok()?
    }

    /// Cleans the records that are due, at most `limit` of them (0: 100). Call it when the app
    /// starts, on a background thread, and once a day while it runs.
    pub fn purge(&self, limit: usize) -> Result<PurgeResult, Error> {
        let limit = if limit == 0 { PURGE } else { limit };
        // One more than asked for, to tell whether anything is left.
        let due = self.inner.store.due(self.now(), limit.saturating_add(1));
        let due = due.map_err(Error::store)?;
        let mut result = PurgeResult {
            more: due.len() > limit,
            ..PurgeResult::default()
        };
        for user in due.iter().take(limit) {
            match self.clean(user, self.erased(user), true) {
                Ok(true) => result.cleaned += 1,
                Ok(false) => {}
                Err(_) => result.failed += 1,
            }
        }
        Ok(result)
    }

    /// What the core is.
    pub fn version(&self) -> CoreVersion {
        CoreVersion {
            version: env!("CARGO_PKG_VERSION"),
            contract: crate::CONTRACT,
            reads: crate::state::READS.to_vec(),
            writes: crate::state::WRITES,
        }
    }

    fn now(&self) -> u64 {
        let now = match &self.inner.now {
            Some(now) => now(),
            None => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |time| {
                    u64::try_from(time.as_millis()).unwrap_or(MAX_NUMBER)
                }),
        };
        now.min(MAX_NUMBER)
    }

    /// Whether what began at `started` is too old to be finished. A clock that was set back must not
    /// make it younger.
    fn too_late(&self, started: u64) -> bool {
        self.now().abs_diff(started) > ANSWER_LIFE
    }

    fn all_erased(&self) -> RwLockReadGuard<'_, HashMap<String, Erased>> {
        let erased = self.inner.erased.read();
        erased.unwrap_or_else(PoisonError::into_inner)
    }

    fn erasing(&self) -> RwLockWriteGuard<'_, HashMap<String, Erased>> {
        let erased = self.inner.erased.write();
        erased.unwrap_or_else(PoisonError::into_inner)
    }

    fn erased(&self, user: &str) -> Erased {
        self.all_erased().get(user).copied().unwrap_or_default()
    }
}

/// The memory of one person.
#[derive(Clone, Debug)]
pub struct UserMemory {
    memory: Memory,
    id: String,
}

impl UserMemory {
    /// What the assistant should know before it answers the message. It takes as long as the store
    /// does, and never fails an answer: see `error`.
    pub fn recall(&self, message: &str) -> RecallResult {
        let memory = &self.memory;
        let (started, erased) = (memory.now(), memory.erased(&self.id));
        let (result, stale) = match self.look(message) {
            Ok(found) => found,
            Err(error) => {
                let error = Some(error);
                let empty = RecallResult::default();
                (RecallResult { error, ..empty }, false)
            }
        };
        let mut counted = Counted::default();
        counted.add("answers", 1);
        counted.add("withMemory", u64::from(!result.block.is_empty()));
        counted.add("recallMs", memory.now().saturating_sub(started));
        counted.failure(result.error.as_ref());
        memory.count_and(&self.id, erased, counted, move |memory, user| {
            if stale {
                // A cleaning that fails is done by a later call, or by `purge`.
                let _ = memory.clean(user, erased, false);
            }
        });
        result
    }

    fn look(&self, message: &str) -> Result<(RecallResult, bool), Error> {
        let state = state_of(self.memory.load(&self.id)?);
        let args = vec![("message", message.into())];
        let reply = self.memory.invoke("recall", state, args)?;
        let result = RecallResult {
            block: reply.get("block")?,
            used: reply.get("used")?,
            total: reply.get("total")?,
            error: None,
        };
        Ok((result, reply.get("stale")?))
    }

    /// What the person does with single notes.
    pub fn notes(&self) -> Notes {
        Notes::new(self.clone())
    }

    /// Takes back changes by their numbers.
    pub fn undo(&self, numbers: &[u64]) -> Result<UndoResult, Error> {
        let mut result = UndoResult::default();
        if numbers.is_empty() {
            return Ok(result);
        }
        let erased = self.memory.erased(&self.id);
        let numbers = Value::Arr(numbers.iter().map(|&n| n.into()).collect());
        self.memory.update(&self.id, erased, |current| {
            let args = vec![("n", numbers.clone())];
            let reply = self.memory.invoke("undo", state_of(current), args)?;
            result = UndoResult {
                undone: reply.get("undone")?,
                refused: reply.get("refused")?,
            };
            if result.undone.is_empty() {
                return Ok(None);
            }
            reply.write().map(Some)
        })?;
        let mut counted = Counted::default();
        counted.undone(&result.undone);
        self.memory.count(&self.id, erased, counted);
        Ok(result)
    }

    /// Removes what was learned from these conversations. It cannot be undone.
    pub fn drop_conversations(&self, ids: &[impl AsRef<str>]) -> Result<Vec<Change>, Error> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids = ids.iter().map(|id| id.as_ref().into()).collect();
        // Saved even when no note goes: it stops a learn from one of these conversations.
        self.by_hand(
            "drop",
            &vec![("from", Value::Arr(ids))],
            Counted::default(),
            None,
        )
    }

    /// Whether memory is switched on.
    pub fn enabled(&self) -> Result<bool, Error> {
        let state = self.memory.read(&self.id)?;
        Ok(state.is_none_or(|state| switched_on(&state)))
    }

    /// Switches memory on or off; with `clear` also removes every note.
    pub fn set_enabled(&self, on: bool, clear: bool) -> Result<(), Error> {
        let erased = self.memory.erased(&self.id);
        let (mut turned, mut removed) = (false, 0);
        let step = |current| {
            let mut state = state_of(current);
            turned = switched_on(&state) != on;
            if clear {
                removed = length(&state, "notes");
                let cleared = self.memory.invoke("clear", state, Args::new())?;
                state = cleared.write()?.state;
            }
            let switched = self
                .memory
                .invoke("switch", state, vec![("on", on.into())])?;
            switched.write().map(Some)
        };
        if clear {
            self.memory.update_erasing(&self.id, erased, step)?;
        } else {
            self.memory.update(&self.id, erased, step)?;
        }
        let mut counted = Counted::default();
        counted.add("edited", removed as u64);
        if turned {
            counted.add(if on { "turnedOn" } else { "turnedOff" }, 1);
        }
        self.memory.count(&self.id, erased, counted);
        Ok(())
    }

    /// Removes the record and the counters of the person. Whatever began before it, here or in a clone
    /// of the [`Memory`], writes nothing after it. Another process does not know of it.
    pub fn forget(&self) -> Result<(), Error> {
        let mut all = self.memory.erasing();
        self.memory
            .inner
            .store
            .forget(&self.id)
            .map_err(Error::store)?;
        all.entry(self.id.clone()).or_default().forgets += 1;
        Ok(())
    }

    /// Applies one change to a fresh read, saves and counts it. With `begun` it is a change that began
    /// earlier, and nothing may have been erased after that.
    fn by_hand(
        &self,
        operation: &'static str,
        args: &Args,
        mut counted: Counted,
        begun: Option<Begun>,
    ) -> Result<Vec<Change>, Error> {
        let erased = begun.map_or_else(|| self.memory.erased(&self.id), |begun| begun.erased);
        let mut changes = Vec::new();
        let step = |current: Option<Loaded>| {
            // Another process may have forgotten the person.
            if current.is_none() && begun.is_some_and(|begun| begun.known) {
                return Err(Code::Stale.into());
            }
            let state = state_of(current);
            let reply = self.memory.invoke(operation, state, args.clone())?;
            changes = reply.get("changes")?;
            reply.write().map(Some)
        };
        match begun {
            Some(_) => self.memory.update_unless_erased(&self.id, erased, step)?,
            None => self.memory.update(&self.id, erased, step)?,
        }
        counted.changes(&changes);
        self.memory.count(&self.id, erased, counted);
        Ok(changes)
    }
}
