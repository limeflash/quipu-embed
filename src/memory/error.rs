//! Why something was not done.

use std::fmt;

use super::StoreError;

macro_rules! codes {
    ($($(#[$doc:meta])+ $variant:ident = $name:literal,)+) => {
        /// Why something was not done: a failure of a call, or the reason of one refusal. The words
        /// are those of the wrappers for other languages.
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum Code {
            $($(#[$doc])+ $variant,)+
            /// A word this version does not know.
            Other(String),
        }

        impl Code {
            /// The word, as the statistics keep it.
            pub fn as_str(&self) -> &str {
                match self {
                    $(Code::$variant => $name,)+
                    Code::Other(name) => name,
                }
            }
        }

        impl From<&str> for Code {
            fn from(name: &str) -> Code {
                match name {
                    $($name => Code::$variant,)+
                    other => Code::Other(other.to_owned()),
                }
            }
        }
    };
}

codes! {
    /// The stored record is damaged. Nothing is written over it.
    State = "state",
    /// A newer version wrote the record. Leave it as it is and take a version that fits.
    Newer = "newer",
    /// The reply of the model is not what was asked for.
    Answer = "answer",
    /// Out of time: the model, or an answer that came more than an hour after its question.
    Timeout = "timeout",
    /// The app cancelled the call.
    Aborted = "aborted",
    /// Someone else wrote the record first, three times over.
    Conflict = "conflict",
    /// The [`Store`](crate::Store) failed.
    Store = "store",
    /// The model failed.
    Model = "model",
    /// The core failed: a defect of this library.
    Core = "core",
    /// A wrong argument.
    Input = "input",
    /// The quote is not in the person's message.
    Quote = "quote",
    /// There is no such note, or it changed meanwhile.
    Id = "id",
    /// The text is empty.
    Text = "text",
    /// The text is over the limit.
    Long = "long",
    /// It looks like a password, a key or the number of a card.
    Secret = "secret",
    /// The note is there already.
    Known = "known",
    /// It came from a message whose note the person undid or removed.
    Forgotten = "forgotten",
    /// There is no room for one more note.
    Full = "full",
    /// Not a change, or not a note.
    Shape = "shape",
    /// Memory was forgotten, cleared, dropped or switched since then.
    Stale = "stale",
    /// An imported note has a date that is no date.
    Date = "date",
    /// The note was changed after the change to undo.
    Changed = "changed",
    /// The change to undo is no longer known.
    Gone = "gone",
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What every failure of this library is. The text of a note, a message or an answer is never in it;
/// what the store said is its `source`, and only there: it may hold anything.
pub struct Error {
    code: Code,
    source: Option<StoreError>,
}

impl Error {
    /// Why.
    pub fn code(&self) -> &Code {
        &self.code
    }

    pub(super) fn store(source: StoreError) -> Error {
        Error {
            code: Code::Store,
            source: Some(source),
        }
    }
}

impl From<Code> for Error {
    fn from(code: Code) -> Error {
        Error { code, source: None }
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Error")
            .field("code", &self.code)
            .finish_non_exhaustive()
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "quipu-embed: {}", self.code)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.source {
            Some(source) => Some(source.as_ref()),
            None => None,
        }
    }
}
