//! What the person does with single notes by hand.

use std::fmt;

use super::{
    Change, Code, Erased, Error, ImportNote, ImportResult, ModelReply, ModelRequest, Note, Person,
    UserMemory,
    counters::Counted,
    learn::request,
    records::{Args, length, state_of},
    types::{part, write_people},
};
use crate::json::{self, Value};

/// The notes of one person. Everything here gives an error when it fails, and a change that is
/// refused has the reason as its [`Code`].
#[derive(Clone, Debug)]
pub struct Notes {
    user: UserMemory,
}

/// A note written by hand on its way into memory, while the model chooses its group and its person.
/// It is saved by [`apply`](Adding::apply) or by [`without_model`](Adding::without_model); dropped,
/// **the note is lost**.
#[must_use = "dropped, the person's note is lost"]
pub struct Adding {
    user: UserMemory,
    args: Args,
    request: ModelRequest,
    started: u64,
    erased: Erased,
}

impl fmt::Debug for Adding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Adding").finish_non_exhaustive()
    }
}

impl Notes {
    pub(super) fn new(user: UserMemory) -> Notes {
        Notes { user }
    }

    /// The notes in the order of their ids.
    pub fn list(&self) -> Result<Vec<Note>, Error> {
        match self.user.memory.read(&self.user.id)? {
            Some(state) => part(&state, "notes").ok_or_else(|| Code::Core.into()),
            None => Ok(Vec::new()),
        }
    }

    /// The whole record as JSON; `None` when there is none.
    pub fn export(&self) -> Result<Option<String>, Error> {
        let state = self.user.memory.read(&self.user.id)?;
        Ok(state.map(|state| json::to_string(&state)))
    }

    fn args(&self, text: &str, people: &[Person]) -> Args {
        vec![
            ("text", text.into()),
            ("people", write_people(people)),
            ("rules", self.user.memory.inner.rules.clone()),
        ]
    }

    /// Writes a note by hand, without the model. It gets the fallback group.
    pub fn add(&self, text: &str) -> Result<Vec<Change>, Error> {
        let args = self.args(text, &[]);
        self.user
            .by_hand("add", &args, Counted::default(), || Ok(()))
    }

    /// Begins to write a note by hand, with the group and the person that the model chooses. A note
    /// that would be refused, a password for one, is an error here and never reaches the model.
    pub fn prepare_add(&self, text: &str, people: &[Person]) -> Result<Adding, Error> {
        let memory = &self.user.memory;
        let started = memory.now();
        let erased = memory.erased(&self.user.id);
        let args = self.args(text, people);
        // A dry run: what it gives is not saved.
        let state = state_of(memory.load(&self.user.id)?);
        memory.invoke("add", state, args.clone())?;
        let mut sort = args.clone();
        sort.push(("schema", true.into()));
        let reply = memory.invoke("sort", Value::Null, sort)?;
        Ok(Adding {
            user: self.user.clone(),
            args,
            request: request(&reply)?,
            started,
            erased,
        })
    }

    /// Moves in up to 200 notes the app already has, in one save and without the model. The results
    /// are in the order of the notes. It may be repeated: a note taken before makes no second copy.
    pub fn import(
        &self,
        notes: &[ImportNote],
        people: &[Person],
    ) -> Result<Vec<ImportResult>, Error> {
        let mut results: Vec<ImportResult> = Vec::new();
        if notes.is_empty() {
            return Ok(results);
        }
        let memory = &self.user.memory;
        let args: Args = vec![
            (
                "notes",
                Value::Arr(notes.iter().map(ImportNote::write).collect()),
            ),
            ("people", write_people(people)),
            ("rules", memory.inner.rules.clone()),
        ];
        // Nothing is counted: an import is the doing of neither the model nor the person.
        memory.update(&self.user.id, |current| {
            let reply = memory.invoke("import", state_of(current), args.clone())?;
            results = reply.get("results")?;
            if results.iter().all(|result| result.reason.is_some()) {
                return Ok(None);
            }
            reply.write().map(Some)
        })?;
        Ok(results)
    }

    /// Corrects the text of a note, and its group when one is given.
    pub fn edit(&self, id: u64, text: &str, group: Option<&str>) -> Result<Vec<Change>, Error> {
        let args = vec![
            ("id", id.into()),
            ("text", text.into()),
            ("group", group.into()),
            ("rules", self.user.memory.inner.rules.clone()),
        ];
        self.user
            .by_hand("edit", &args, Counted::default(), || Ok(()))
    }

    /// Removes a note; the message it came from cannot bring it back.
    pub fn remove(&self, id: u64) -> Result<Vec<Change>, Error> {
        let args = vec![("id", id.into())];
        self.user
            .by_hand("remove", &args, Counted::default(), || Ok(()))
    }

    /// Removes every note. It cannot be undone.
    pub fn clear(&self) -> Result<(), Error> {
        let memory = &self.user.memory;
        let mut removed = 0;
        let note = |erased: &mut Erased| erased.clears += 1;
        memory.erasing(&self.user.id, note, || {
            memory.update(&self.user.id, |current| {
                let state = state_of(current);
                removed = length(&state, "notes");
                memory
                    .invoke("clear", state, Args::new())?
                    .write()
                    .map(Some)
            })
        })?;
        let mut counted = Counted::default();
        counted.add("edited", removed as u64);
        memory.count(&self.user.id, counted);
        Ok(())
    }
}

impl Adding {
    /// What to ask the model.
    pub fn request(&self) -> &ModelRequest {
        &self.request
    }

    /// Saves the note in the place the model chose. With a reply that cannot be read it is saved
    /// without one.
    pub fn apply(self, reply: impl Into<ModelReply>) -> Result<Vec<Change>, Error> {
        let reply = reply.into();
        let counted = || {
            let mut counted = Counted::default();
            counted.tokens(reply.tokens);
            counted
        };
        let mut args = self.args.clone();
        args.push(("answer", reply.text.as_str().into()));
        match self.save(&args, counted()) {
            Err(error) if *error.code() == Code::Answer => self.save(&self.args, counted()),
            done => done,
        }
    }

    /// Saves the note without a place, for when the model gave no reply.
    pub fn without_model(self) -> Result<Vec<Change>, Error> {
        self.save(&self.args, Counted::default())
    }

    /// Too late after an hour: [`Code::Timeout`]. When the person cleared or forgot everything
    /// meanwhile, the note was written before that and goes too: [`Code::Stale`].
    fn save(&self, args: &Args, counted: Counted) -> Result<Vec<Change>, Error> {
        let memory = &self.user.memory;
        if memory.too_late(self.started) {
            return Err(Code::Timeout.into());
        }
        self.user.by_hand("add", args, counted, || {
            if memory.erased(&self.user.id) == self.erased {
                Ok(())
            } else {
                Err(Code::Stale.into())
            }
        })
    }
}
