//! Calls of the core, and the record of one person as it is read from the store and written back.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::{
    Code, Erased, Error, Memory,
    types::{Part, part},
};
use crate::json::{self, Value, object};

/// How often a change is made again when someone else wrote first.
const ATTEMPTS: usize = 3;

/// What a call of the core takes beside the common input.
pub(super) type Args = Vec<(&'static str, Value)>;

/// A reply of the core.
pub(super) struct Reply(Value);

impl Reply {
    pub(super) fn get<T: Part>(&self, key: &str) -> Result<T, Error> {
        part(&self.0, key).ok_or_else(|| Code::Core.into())
    }

    /// The new record, to be saved.
    pub(super) fn write(self) -> Result<Write, Error> {
        let purge_at = self.get("purgeAt")?;
        let Value::Obj(members) = self.0 else {
            return Err(Code::Core.into());
        };
        let state = members.into_iter().find(|(key, _)| key == "state");
        let (_, state) = state.ok_or(Code::Core)?;
        Ok(Write { state, purge_at })
    }
}

pub(super) struct Write {
    pub(super) state: Value,
    purge_at: Option<u64>,
}

/// A record that is there.
pub(super) struct Loaded {
    pub(super) state: Value,
    rev: i64,
}

/// What ends a change that is under way, beside what the record itself says.
#[derive(Clone, Copy)]
enum Guard {
    /// The person was forgotten since then.
    Forgotten(Erased),
    /// Forgotten, or every note was removed by hand.
    Erased(Erased),
    /// The same as `Forgotten`; and this change removes every note itself.
    Erasing(Erased),
}

/// The state to give to the core: null when there is no record.
pub(super) fn state_of(record: Option<Loaded>) -> Value {
    record.map_or(Value::Null, |record| record.state)
}

/// Memory is off only when the record says so.
pub(super) fn switched_on(state: &Value) -> bool {
    state.get("on") != Some(&Value::Bool(false))
}

/// The number of items in one list of the record.
pub(super) fn length(state: &Value, list: &str) -> usize {
    state
        .get(list)
        .and_then(Value::as_array)
        .map_or(0, <[Value]>::len)
}

impl Memory {
    pub(super) fn invoke(
        &self,
        operation: &'static str,
        state: Value,
        args: Args,
    ) -> Result<Reply, Error> {
        let mut members = vec![
            ("do", operation.into()),
            ("state", state),
            ("now", self.now().into()),
            ("limits", self.inner.limits.clone()),
        ];
        members.extend(args);
        let request = object(members);
        // A panic is a defect of the core; where the program unwinds it must not end the app's thread.
        match catch_unwind(AssertUnwindSafe(|| crate::answer(&request))) {
            Ok(Ok(fields)) => Ok(Reply(object(fields))),
            Ok(Err(reason)) => Err(Code::from(reason).into()),
            Err(_) => Err(Code::Core.into()),
        }
    }

    pub(super) fn load(&self, user: &str) -> Result<Option<Loaded>, Error> {
        let Some(record) = self.inner.store.load(user).map_err(Error::store)? else {
            return Ok(None);
        };
        // A record that says nothing is damaged. The core would take it for a new person, and the
        // next save would write over it.
        match json::parse(&record.data) {
            Some(Value::Obj(members)) if !members.is_empty() => Ok(Some(Loaded {
                state: Value::Obj(members),
                rev: record.rev,
            })),
            _ => Err(Code::State.into()),
        }
    }

    /// Reads the record, lets `step` change it and saves what `step` gives, nothing for `None`. When
    /// someone else wrote first, all of it is done again. When the person was forgotten meanwhile,
    /// nothing is saved and the error is `stale`.
    pub(super) fn update(
        &self,
        user: &str,
        step: impl FnMut(Option<Loaded>) -> Result<Option<Write>, Error>,
    ) -> Result<(), Error> {
        self.update_since(user, self.erased(user), step)
    }

    /// The same for a change that began earlier, when so much was erased.
    pub(super) fn update_since(
        &self,
        user: &str,
        since: Erased,
        step: impl FnMut(Option<Loaded>) -> Result<Option<Write>, Error>,
    ) -> Result<(), Error> {
        self.guarded(user, Guard::Forgotten(since), step)
    }

    /// The same, but the end of all notes ends this change too.
    pub(super) fn update_unless_erased(
        &self,
        user: &str,
        since: Erased,
        step: impl FnMut(Option<Loaded>) -> Result<Option<Write>, Error>,
    ) -> Result<(), Error> {
        self.guarded(user, Guard::Erased(since), step)
    }

    /// For the change that removes every note.
    pub(super) fn update_erasing(
        &self,
        user: &str,
        step: impl FnMut(Option<Loaded>) -> Result<Option<Write>, Error>,
    ) -> Result<(), Error> {
        self.guarded(user, Guard::Erasing(self.erased(user)), step)
    }

    fn guarded(
        &self,
        user: &str,
        guard: Guard,
        mut step: impl FnMut(Option<Loaded>) -> Result<Option<Write>, Error>,
    ) -> Result<(), Error> {
        for _ in 0..ATTEMPTS {
            let current = self.load(user)?;
            let rev = current.as_ref().map(|record| record.rev);
            let Some(write) = step(current)? else {
                return Ok(());
            };
            let data = json::to_string(&write.state);
            if self.save(user, &data, rev, write.purge_at, guard)? {
                return Ok(());
            }
        }
        Err(Code::Conflict.into())
    }

    /// One step for whoever erases: the look at what was erased and the save. Between the two a
    /// `forget` would find nothing to remove, and the save would begin a new record after it.
    fn save(
        &self,
        user: &str,
        data: &str,
        rev: Option<i64>,
        purge_at: Option<u64>,
        guard: Guard,
    ) -> Result<bool, Error> {
        let save = || self.inner.store.save(user, data, rev, purge_at);
        let fits = |now: Erased| match guard {
            Guard::Forgotten(since) | Guard::Erasing(since) => now.forgets == since.forgets,
            Guard::Erased(since) => now == since,
        };
        let saved = if let Guard::Erasing(_) = guard {
            let mut all = self.erasing();
            let erased = all.entry(user.to_owned()).or_default();
            if !fits(*erased) {
                return Err(Code::Stale.into());
            }
            let saved = save();
            // One that failed may have been written all the same.
            if !matches!(saved, Ok(false)) {
                erased.clears += 1;
            }
            saved
        } else {
            let all = self.all_erased();
            if !fits(all.get(user).copied().unwrap_or_default()) {
                return Err(Code::Stale.into());
            }
            save()
        };
        saved.map_err(Error::store)
    }

    /// The record as the core reads it: checked, and without what is more than a day old.
    pub(super) fn read(&self, user: &str) -> Result<Option<Value>, Error> {
        let Some(record) = self.load(user)? else {
            return Ok(None);
        };
        let write = self.invoke("prune", record.state, Args::new())?.write()?;
        Ok(Some(write.state))
    }

    /// Saves the record without old log entries. With `always` an unchanged one is saved too, which
    /// corrects the time kept beside it. False when there is no record.
    pub(super) fn clean(&self, user: &str, always: bool) -> Result<bool, Error> {
        let mut found = false;
        let cleaned = self.update(user, |current| {
            found = current.is_some();
            let Some(record) = current else {
                return Ok(None);
            };
            let pruned = self.invoke("prune", record.state, Args::new())?;
            if !always && !pruned.get::<bool>("changed")? {
                return Ok(None);
            }
            pruned.write().map(Some)
        });
        match cleaned {
            Err(error) if *error.code() == Code::Stale => Ok(false),
            cleaned => cleaned.map(|()| found),
        }
    }
}
