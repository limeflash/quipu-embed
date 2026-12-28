//! What goes in and what comes out, and how it is read from the replies of the core.

use std::sync::Arc;

use super::{Code, Error};
use crate::json::{MAX_NUMBER, Value, object};

/// What the app decides once. Write `..Options::default()`: a new field is no breaking change.
#[derive(Clone, Default)]
pub struct Options {
    /// What to remember and how to write it down.
    pub rules: Rules,
    /// How much of it.
    pub limits: Limits,
    /// The clock, in milliseconds since 1970; `None`: that of the system.
    pub now: Option<Arc<dyn Fn() -> u64 + Send + Sync>>,
    /// Minutes east of UTC at that time, for the days of the statistics; `None`: UTC.
    pub utc_offset: Option<Arc<dyn Fn(u64) -> i32 + Send + Sync>>,
    /// Takes the counters and the cleaning that follow an answer. It must run the job, at any time and
    /// on any thread. Without it **every recall writes to the store before it returns**.
    pub background: Option<Background>,
}

/// Runs a job later: see [`Options::background`].
pub type Background = Arc<dyn Fn(Job) + Send + Sync>;

/// What follows an answer. One that is lost loses numbers, never notes.
pub type Job = Box<dyn FnOnce() + Send>;

/// The rules of the app. Empty texts mean the defaults of the core.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    /// What is worth remembering.
    pub remember: String,
    /// What not to remember, beside what the core leaves out itself.
    pub skip: String,
    /// How notes address the person.
    pub wording: String,
    /// The kinds of notes.
    pub groups: Vec<Group>,
    /// The group of a note with an unknown group or none.
    pub fallback: String,
}

/// A kind of note.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Group {
    /// The app's id of it.
    pub id: String,
    /// What belongs there, for the model.
    pub about: String,
}

/// Somebody a note may be about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Person {
    /// The app's id of them.
    pub id: String,
    /// How the person calls them.
    pub name: String,
}

/// How much is kept and given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Notes of one person: 200.
    pub notes: usize,
    /// Characters of a note: 400.
    pub text: usize,
    /// Characters of all notes that a model is given at once: 6000.
    pub block: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            notes: 200,
            text: 400,
            block: 6000,
        }
    }
}

/// One message of the person to the assistant. Never a transcript or a letter: other people speak
/// there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LearnInput {
    /// What the person wrote.
    pub message: String,
    /// The assistant's reply before it, whole; may be empty.
    pub before: String,
    /// The app's id of the conversation; may be empty.
    pub from: String,
    /// Whom notes may be about.
    pub people: Vec<Person>,
}

/// What to ask the model.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModelRequest {
    /// The system text.
    pub system: String,
    /// The text of the user.
    pub user: String,
    /// A JSON schema of the reply, for a model that can be held to one. Put it into the request as the
    /// text it is: a JSON library that sorts keys would spoil it.
    pub schema: String,
}

/// What the model said and what it cost.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelReply {
    /// The whole reply.
    pub text: String,
    /// For the statistics; zeros when not known.
    pub tokens: Tokens,
}

impl From<String> for ModelReply {
    fn from(text: String) -> ModelReply {
        ModelReply {
            text,
            tokens: Tokens::default(),
        }
    }
}

impl From<&str> for ModelReply {
    fn from(text: &str) -> ModelReply {
        text.to_owned().into()
    }
}

/// Tokens of one call of the model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    /// Of the request.
    pub input: u64,
    /// Of the reply.
    pub output: u64,
}

/// What the person directly asks for in a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Asked {
    /// To remember something.
    Remember,
    /// To forget something.
    Forget,
}

/// Who wrote a note or made a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Author {
    /// The model, from a conversation.
    Model,
    /// The person, by hand.
    User,
}

/// What was done to a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Action {
    /// It is new.
    Add,
    /// It says something else now.
    Replace,
    /// It is gone.
    Remove,
}

/// One thing remembered about the person. Times are milliseconds since 1970.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Note {
    /// Never used twice.
    pub id: u64,
    /// One short sentence.
    pub text: String,
    /// The id of its group; may be empty.
    pub group: String,
    /// The id of the person it is about; may be empty.
    pub person: String,
    /// Who wrote it.
    pub source: Author,
    /// The conversation it came from; may be empty.
    pub from: String,
    /// The person's own words behind it.
    pub quote: String,
    /// The text before the model replaced it.
    pub before: Option<String>,
    /// The conversation that text came from.
    pub before_from: String,
    /// The fingerprint of the message behind the note.
    pub message: String,
    /// When it was made.
    pub created: u64,
    /// When it was last changed.
    pub changed: u64,
}

/// One change that was made.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Change {
    /// The number that `undo` takes.
    pub n: u64,
    /// What was done.
    pub action: Action,
    /// The note.
    pub id: u64,
    /// Its text; for a removed note the text that was removed.
    pub text: String,
    /// Its group.
    pub group: String,
    /// The text before the model replaced it.
    pub before: Option<String>,
    /// Who did it.
    pub by: Author,
}

/// A change of the model that was not made.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Refusal {
    /// Its place in the reply of the model.
    pub index: usize,
    /// Why.
    pub reason: Code,
}

/// A change that was not undone.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct UndoRefusal {
    /// The number of the change.
    pub n: u64,
    /// Why.
    pub reason: Code,
}

/// A note that was given to the assistant.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct UsedNote {
    /// Its id, which also stands in the block.
    pub id: u64,
    /// Its text.
    pub text: String,
}

/// What the assistant should know before it answers.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct RecallResult {
    /// The notes as text for the assistant; empty when there are none.
    pub block: String,
    /// The notes in it.
    pub used: Vec<UsedNote>,
    /// How many notes the person has.
    pub total: usize,
    /// Why the block is empty, when something went wrong.
    pub error: Option<Error>,
}

/// What was remembered from a message.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct LearnResult {
    /// What was done.
    pub changes: Vec<Change>,
    /// What the model proposed and the checks refused.
    pub refused: Vec<Refusal>,
    /// What the person directly asked for.
    pub asked: Option<Asked>,
    /// Why nothing was learned, when something went wrong.
    pub error: Option<Error>,
}

/// What was undone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct UndoResult {
    /// The changes that were taken back.
    pub undone: Vec<Change>,
    /// Those that were not.
    pub refused: Vec<UndoRefusal>,
}

/// A note the app already has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportNote {
    /// What it says.
    pub text: String,
    /// The id of its group; may be empty.
    pub group: String,
    /// The id of the person it is about; may be empty.
    pub person: String,
    /// When it was made, in milliseconds since 1970; `None`: not known, and it is now.
    pub created: Option<u64>,
}

/// What became of one imported note.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ImportResult {
    /// The new note, or the one that is there for [`Code::Known`].
    pub id: Option<u64>,
    /// Why it was not taken; `None` for a note that was.
    pub reason: Option<Code>,
}

/// What a purge did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PurgeResult {
    /// Records that are clean now.
    pub cleaned: usize,
    /// Records that could not be cleaned. They stay due.
    pub failed: usize,
    /// More records are due.
    pub more: bool,
}

/// What the core is and which record formats it understands.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CoreVersion {
    /// The version of this library.
    pub version: &'static str,
    /// The number of the agreement with the wrappers.
    pub contract: u64,
    /// The formats it reads.
    pub reads: Vec<u64>,
    /// The format it writes.
    pub writes: u64,
}

/// A number as the core takes it.
pub(super) fn count(number: usize) -> Value {
    (number as u64).min(MAX_NUMBER).into()
}

impl Rules {
    pub(super) fn write(&self) -> Value {
        let groups = self.groups.iter().map(|group| {
            object([
                ("id", group.id.as_str().into()),
                ("about", group.about.as_str().into()),
            ])
        });
        object([
            ("remember", self.remember.as_str().into()),
            ("skip", self.skip.as_str().into()),
            ("wording", self.wording.as_str().into()),
            ("groups", Value::Arr(groups.collect())),
            ("fallback", self.fallback.as_str().into()),
        ])
    }
}

impl Limits {
    pub(super) fn write(&self) -> Value {
        object([
            ("notes", count(self.notes)),
            ("text", count(self.text)),
            ("block", count(self.block)),
        ])
    }
}

pub(super) fn write_people(people: &[Person]) -> Value {
    let people = people.iter().map(|person| {
        object([
            ("id", person.id.as_str().into()),
            ("name", person.name.as_str().into()),
        ])
    });
    Value::Arr(people.collect())
}

impl ImportNote {
    pub(super) fn write(&self) -> Value {
        object([
            ("text", self.text.as_str().into()),
            ("group", self.group.as_str().into()),
            ("person", self.person.as_str().into()),
            ("created", self.created.into()),
        ])
    }
}

/// A part of a reply. The core is linked in, so one that is not there is a defect.
pub(super) trait Part: Sized {
    fn read(value: &Value) -> Option<Self>;
}

/// The value under `key`.
pub(super) fn part<T: Part>(value: &Value, key: &str) -> Option<T> {
    T::read(value.get(key)?)
}

impl Part for u64 {
    fn read(value: &Value) -> Option<u64> {
        value.as_number()
    }
}

impl Part for usize {
    fn read(value: &Value) -> Option<usize> {
        value.as_number()?.try_into().ok()
    }
}

impl Part for bool {
    fn read(value: &Value) -> Option<bool> {
        value.as_bool()
    }
}

impl Part for String {
    fn read(value: &Value) -> Option<String> {
        value.as_str().map(str::to_owned)
    }
}

impl Part for Code {
    fn read(value: &Value) -> Option<Code> {
        value.as_str().map(Code::from)
    }
}

impl<T: Part> Part for Option<T> {
    fn read(value: &Value) -> Option<Option<T>> {
        match value {
            Value::Null => Some(None),
            value => T::read(value).map(Some),
        }
    }
}

impl<T: Part> Part for Vec<T> {
    fn read(value: &Value) -> Option<Vec<T>> {
        value.as_array()?.iter().map(T::read).collect()
    }
}

impl Part for Asked {
    fn read(value: &Value) -> Option<Asked> {
        match value.as_str()? {
            "remember" => Some(Asked::Remember),
            "forget" => Some(Asked::Forget),
            _ => None,
        }
    }
}

impl Part for Author {
    fn read(value: &Value) -> Option<Author> {
        match value.as_str()? {
            "model" => Some(Author::Model),
            "user" => Some(Author::User),
            _ => None,
        }
    }
}

impl Part for Action {
    fn read(value: &Value) -> Option<Action> {
        match value.as_str()? {
            "add" => Some(Action::Add),
            "replace" => Some(Action::Replace),
            "remove" => Some(Action::Remove),
            _ => None,
        }
    }
}

impl Part for Note {
    fn read(value: &Value) -> Option<Note> {
        Some(Note {
            id: part(value, "id")?,
            text: part(value, "text")?,
            group: part(value, "group")?,
            person: part(value, "person")?,
            source: part(value, "source")?,
            from: part(value, "from")?,
            quote: part(value, "quote")?,
            before: part(value, "before")?,
            before_from: part(value, "beforeFrom")?,
            message: part(value, "message")?,
            created: part(value, "created")?,
            changed: part(value, "changed")?,
        })
    }
}

impl Part for Change {
    fn read(value: &Value) -> Option<Change> {
        Some(Change {
            n: part(value, "n")?,
            action: part(value, "do")?,
            id: part(value, "id")?,
            text: part(value, "text")?,
            group: part(value, "group")?,
            before: part(value, "before")?,
            by: part(value, "by")?,
        })
    }
}

impl Part for Refusal {
    fn read(value: &Value) -> Option<Refusal> {
        Some(Refusal {
            index: part(value, "index")?,
            reason: part(value, "reason")?,
        })
    }
}

impl Part for UndoRefusal {
    fn read(value: &Value) -> Option<UndoRefusal> {
        Some(UndoRefusal {
            n: part(value, "n")?,
            reason: part(value, "reason")?,
        })
    }
}

impl Part for UsedNote {
    fn read(value: &Value) -> Option<UsedNote> {
        Some(UsedNote {
            id: part(value, "id")?,
            text: part(value, "text")?,
        })
    }
}

impl Part for ImportResult {
    fn read(value: &Value) -> Option<ImportResult> {
        Some(ImportResult {
            id: part(value, "id")?,
            reason: part(value, "reason")?,
        })
    }
}
