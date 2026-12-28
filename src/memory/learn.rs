//! Learning from a message in two steps, with the app's call of its model between them.

use std::fmt;

use super::{
    Asked, Code, Erased, Error, LearnInput, LearnResult, ModelReply, ModelRequest, Tokens,
    UserMemory,
    counters::Counted,
    records::{Args, Reply, length, state_of, switched_on},
    types::write_people,
};
use crate::json::Value;

/// What to do after [`UserMemory::prepare_learn`].
#[derive(Debug)]
#[must_use = "nothing is learned until the model is asked"]
pub enum Prepared {
    /// Ask the model and give its reply to [`Learning::apply`].
    Ask(Learning),
    /// There is nothing to ask: memory is switched off, or the `error` says what went wrong.
    Done(LearnResult),
}

/// One message on its way into memory. It may go to another thread, or wait for an async call.
/// Dropped, it does nothing at all: that is how an app cancels.
#[must_use = "dropped, it learns nothing"]
pub struct Learning {
    user: UserMemory,
    input: LearnInput,
    people: Value,
    request: ModelRequest,
    asked: Option<Asked>,
    /// The record the model is shown; `None` when there was none.
    seen: Option<Value>,
    started: u64,
    /// What was erased before it began: whoever forgets the person after that ends it.
    erased: Erased,
}

impl fmt::Debug for Learning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Learning").finish_non_exhaustive()
    }
}

pub(super) fn request(reply: &Reply) -> Result<ModelRequest, Error> {
    Ok(ModelRequest {
        system: reply.get("system")?,
        user: reply.get("user")?,
        schema: reply.get("schema")?,
    })
}

impl UserMemory {
    /// Begins to learn from a message: reads the record and says what to ask the model. Meant to run
    /// beside the answer.
    pub fn prepare_learn(&self, input: LearnInput) -> Prepared {
        let (started, erased) = (self.memory.now(), self.memory.erased(&self.id));
        let result = match self.begin(input, started, erased) {
            Ok(Prepared::Ask(learning)) => return Prepared::Ask(learning),
            Ok(Prepared::Done(result)) => result,
            Err(error) => failure(error),
        };
        Prepared::Done(self.learned(result, started, erased, Tokens::default()))
    }

    fn begin(&self, input: LearnInput, started: u64, erased: Erased) -> Result<Prepared, Error> {
        let seen = self.memory.load(&self.id)?.map(|record| record.state);
        let people = write_people(&input.people);
        let args = vec![
            ("message", input.message.as_str().into()),
            ("before", input.before.as_str().into()),
            ("people", people.clone()),
            ("rules", self.memory.inner.rules.clone()),
            ("schema", true.into()),
        ];
        let state = seen.clone().unwrap_or(Value::Null);
        let reply = self.memory.invoke("prepare", state, args)?;
        let asked = reply.get("asked")?;
        if seen.as_ref().is_some_and(|state| !switched_on(state)) {
            let nothing = LearnResult::default();
            return Ok(Prepared::Done(LearnResult { asked, ..nothing }));
        }
        Ok(Prepared::Ask(Learning {
            user: self.clone(),
            input,
            people,
            request: request(&reply)?,
            asked,
            seen,
            started,
            erased,
        }))
    }

    /// Counts what came of a message.
    fn learned(
        &self,
        result: LearnResult,
        started: u64,
        erased: Erased,
        tokens: Tokens,
    ) -> LearnResult {
        let mut counted = Counted::default();
        counted.add("learns", 1);
        counted.add("learnMs", self.memory.now().saturating_sub(started));
        counted.tokens(tokens);
        counted.changes(&result.changes);
        counted.failure(result.error.as_ref());
        self.memory.count(&self.id, erased, counted);
        result
    }
}

fn failure(error: Error) -> LearnResult {
    LearnResult {
        error: Some(error),
        ..LearnResult::default()
    }
}

impl Learning {
    /// What to ask the model.
    pub fn request(&self) -> &ModelRequest {
        &self.request
    }

    /// Checks the reply of the model and saves what is worth remembering, onto the record as it is
    /// now. An hour after [`UserMemory::prepare_learn`] it is too late: [`Code::Timeout`].
    pub fn apply(self, reply: impl Into<ModelReply>) -> LearnResult {
        let reply = reply.into();
        let result = self.save(&reply.text).unwrap_or_else(failure);
        self.user
            .learned(result, self.started, self.erased, reply.tokens)
    }

    /// Counts a call of the model that gave no reply: [`Code::Model`], [`Code::Timeout`] or
    /// [`Code::Aborted`]; any other is taken for [`Code::Model`]. An app that does not care may drop the
    /// `Learning` instead.
    pub fn failed(self, code: Code, tokens: Tokens) -> LearnResult {
        // The code becomes the name of a counter, and what a model said has no place there.
        let code = match code {
            Code::Timeout | Code::Aborted => code,
            _ => Code::Model,
        };
        self.user
            .learned(failure(code.into()), self.started, self.erased, tokens)
    }

    fn save(&self, answer: &str) -> Result<LearnResult, Error> {
        let memory = &self.user.memory;
        if memory.too_late(self.started) {
            return Err(Code::Timeout.into());
        }
        let nothing = || LearnResult {
            asked: self.asked,
            ..LearnResult::default()
        };
        let mut result = nothing();
        let saved = memory.update_since(&self.user.id, self.erased, |current| {
            result = nothing();
            // Removed while the model was thinking: it stays removed.
            if self.seen.is_some() && current.is_none() {
                return Ok(None);
            }
            let state = state_of(current);
            let entries = length(&state, "log");
            let reply = memory.invoke("apply", state, self.args(answer))?;
            result = LearnResult {
                changes: reply.get("changes")?,
                refused: reply.get("refused")?,
                asked: reply.get("asked")?,
                error: None,
            };
            let changed = !result.changes.is_empty();
            let write = reply.write()?;

            let dropped = entries > length(&write.state, "log");
            Ok((changed || dropped).then_some(write))
        });
        match saved {
            // Forgotten meanwhile. The record there is now may be another one, begun after it.
            Err(error) if *error.code() == Code::Stale => Ok(nothing()),
            saved => saved.map(|()| result),
        }
    }

    fn args(&self, answer: &str) -> Args {
        vec![
            ("message", self.input.message.as_str().into()),
            ("people", self.people.clone()),
            ("rules", self.user.memory.inner.rules.clone()),
            ("answer", answer.into()),
            ("seen", self.seen.clone().unwrap_or(Value::Null)),
            ("from", self.input.from.as_str().into()),
        ]
    }
}
