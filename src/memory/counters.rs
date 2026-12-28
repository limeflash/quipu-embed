//! The counters of the statistics, and the jobs that follow an answer.

use std::collections::BTreeMap;

use super::{Action, Author, Change, Error, Job, Memory, Tokens, days::Day};

pub(super) const FAILED: &str = "failed_";

/// What is added to a person's day. Zeros are left out: they add nothing.
#[derive(Default)]
pub(super) struct Counted(BTreeMap<String, u64>);

impl Counted {
    pub(super) fn add(&mut self, name: &str, value: u64) {
        if value > 0 {
            let sum = self.0.entry(name.to_owned()).or_default();
            *sum = sum.saturating_add(value);
        }
    }

    pub(super) fn tokens(&mut self, tokens: Tokens) {
        self.add("tokensIn", tokens.input);
        self.add("tokensOut", tokens.output);
    }

    pub(super) fn failure(&mut self, error: Option<&Error>) {
        if let Some(error) = error {
            self.add(&format!("{FAILED}{}", error.code()), 1);
        }
    }

    /// What the model did is counted apart from what the person did by hand.
    pub(super) fn changes(&mut self, changes: &[Change]) {
        for change in changes {
            let name = match (change.by, change.action) {
                (Author::User, _) => "edited",
                (Author::Model, Action::Add) => "added",
                (Author::Model, Action::Replace) => "replaced",
                (Author::Model, Action::Remove) => "removed",
            };
            self.add(name, 1);
        }
    }

    pub(super) fn undone(&mut self, undone: &[Change]) {
        for change in undone {
            let name = match change.by {
                Author::User => "edited",
                Author::Model => "undone",
            };
            self.add(name, 1);
        }
    }
}

impl Memory {
    /// Writes the counters after the call, and then does `more`. Statistics never break a call.
    pub(super) fn count_and(
        &self,
        user: &str,
        counted: Counted,
        more: impl FnOnce(&Memory, &str) + Send + 'static,
    ) {
        // The day is that of the call, also when the job runs later.
        let day = self.today().to_string();
        let (memory, user) = (self.clone(), user.to_owned());
        self.after(Box::new(move || {
            if !counted.0.is_empty() {
                let counters: Vec<_> = counted.0.into_iter().collect();
                let _ = memory.inner.store.count(&user, &day, &counters);
            }
            more(&memory, &user);
        }));
    }

    pub(super) fn count(&self, user: &str, counted: Counted) {
        if !counted.0.is_empty() {
            self.count_and(user, counted, |_, _| {});
        }
    }

    fn after(&self, job: Job) {
        match &self.inner.background {
            Some(background) => background(job),
            None => job(),
        }
    }

    fn today(&self) -> Day {
        let now = self.now();
        let offset = self.inner.utc_offset.as_ref().map_or(0, |at| at(now));
        Day::at(now, offset)
    }
}
