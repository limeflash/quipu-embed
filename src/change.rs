//! Every operation that gives the record back: what the model proposes and what the person does.

use crate::{
    Code, Fields,
    json::{self, MAX_NUMBER, Value, object},
    state::{
        By, Note, Operation, Settings, State, changed_at, list, now, number, optional_string,
        string,
    },
    text::{Asked, Message, fingerprint, flatten, note_text, secret},
};

/// One change that was made, as the reply tells it.
struct Change {
    n: u64,
    operation: Operation,
    id: u64,
    text: String,
    group: String,
    before: Option<String>,
    by: By,
}

impl Change {
    fn new(n: u64, operation: Operation, note: &Note, by: By) -> Change {
        Change {
            n,
            operation,
            id: note.id,
            text: note.text.clone(),
            group: note.group.clone(),
            before: note.before.clone(),
            by,
        }
    }

    fn write(&self) -> Value {
        object([
            ("n", self.n.into()),
            ("do", self.operation.name().into()),
            ("id", self.id.into()),
            ("text", self.text.as_str().into()),
            ("group", self.group.as_str().into()),
            ("before", self.before.as_deref().into()),
            ("by", self.by.name().into()),
        ])
    }
}

fn changes_field(name: &'static str, changes: &[Change]) -> (&'static str, Value) {
    (
        name,
        Value::Arr(changes.iter().map(Change::write).collect()),
    )
}

/// Where a note comes from. The default is the person's own hand.
#[derive(Default)]
struct Origin<'a> {
    from: &'a str,
    quote: &'a str,
    /// The fingerprint of the message.
    message: &'a str,
}

impl Origin<'_> {
    fn by(&self) -> By {
        if self.message.is_empty() {
            By::User
        } else {
            By::Model
        }
    }
}

/// What a note should say and where it belongs.
struct Draft<'a> {
    text: &'a str,
    group: &'a str,
    person: &'a str,
}

fn known(state: &State, text: &str, except: Option<u64>) -> bool {
    let wanted = flatten(text);
    state
        .notes
        .iter()
        .any(|note| Some(note.id) != except && flatten(&note.text) == wanted)
}

fn add(
    state: &mut State,
    settings: &Settings,
    now: u64,
    draft: Draft,
    origin: Origin,
) -> Result<Change, Code> {
    let text = note_text(draft.text, settings.limits.text)?;
    // The quote is stored too, and it is the whole sentence around what the model took.
    if secret(origin.quote) {
        return Err("secret");
    }
    if known(state, &text, None) {
        return Err("known");
    }
    if state.notes.len() >= settings.limits.notes {
        return Err("full");
    }
    let id = state.next;
    if id >= MAX_NUMBER {
        return Err("full");
    }
    state.next = id + 1;
    let note = Note {
        id,
        text,
        group: settings.group(draft.group),
        person: settings.person(draft.person),
        source: origin.by(),
        from: origin.from.to_owned(),
        quote: origin.quote.to_owned(),
        before: None,
        before_from: String::new(),
        message: origin.message.to_owned(),
        created: now,
        changed: now,
    };
    let n = state.record(Operation::Add, id, now, origin.message, None);
    let change = Change::new(n, Operation::Add, &note, origin.by());
    state.insert(note);
    Ok(change)
}

/// Put `note` in the place of the note at `index` and log what was there.
fn rewrite(state: &mut State, index: usize, mut note: Note, now: u64, message: &str) -> Change {
    note.changed = changed_at(now, Some(&state.notes[index]));
    let previous = std::mem::replace(&mut state.notes[index], note);
    let id = previous.id;
    let n = state.record(Operation::Replace, id, now, message, Some(previous));
    let by = if message.is_empty() {
        By::User
    } else {
        By::Model
    };
    Change::new(n, Operation::Replace, &state.notes[index], by)
}

/// The model replaces a note: the earlier text is kept one step back.
fn replace(
    state: &mut State,
    settings: &Settings,
    now: u64,
    index: usize,
    draft: Draft,
    origin: Origin,
) -> Result<Change, Code> {
    let text = note_text(draft.text, settings.limits.text)?;
    if secret(origin.quote) {
        return Err("secret");
    }
    let old = &state.notes[index];
    // A model that says nothing about the place does not mean to move the note.
    let group = match draft.group {
        "" => old.group.clone(),
        group => settings.group(group),
    };
    let person = match draft.person {
        "" => old.person.clone(),
        person => settings.person(person),
    };
    let same_place = group == old.group && person == old.person;
    if known(state, &text, Some(old.id)) || same_place && flatten(&text) == flatten(&old.text) {
        return Err("known");
    }
    let mut note = old.clone();
    if text != old.text {
        note.before = Some(old.text.clone());
        note.before_from.clone_from(&old.from);
    }
    note.text = text;
    note.group = group;
    note.person = person;
    note.source = By::Model;
    note.from = origin.from.to_owned();
    note.quote = origin.quote.to_owned();
    note.message = origin.message.to_owned();
    Ok(rewrite(state, index, note, now, origin.message))
}

/// A correction by hand: only the text and, when given, the group. No `before` is set.
fn edit(state: &mut State, input: &Value, settings: &Settings, now: u64) -> Result<Change, Code> {
    let id = number(input, "id")?;
    let raw = string(input, "text")?;
    let group = match input.get("group") {
        None | Some(Value::Null) => None,
        Some(_) => Some(string(input, "group")?),
    };
    let index = state.position(id).ok_or("id")?;
    let text = note_text(raw, settings.limits.text)?;
    if known(state, &text, Some(id)) {
        return Err("known");
    }
    let mut note = state.notes[index].clone();
    note.text = text;
    if let Some(group) = group {
        note.group = settings.group(group);
    }
    Ok(rewrite(state, index, note, now, ""))
}

/// Take out the note at `index`. `message` is that of the model's request, empty by hand.
fn remove(state: &mut State, index: usize, now: u64, message: &str) -> Change {
    let note = state.notes.remove(index);
    let n = state.record(Operation::Remove, note.id, now, message, Some(note.clone()));
    let by = if message.is_empty() {
        By::User
    } else {
        By::Model
    };
    Change::new(n, Operation::Remove, &note, by)
}

/// What all the proposals of one answer are checked against.
struct Answer<'a> {
    message: Message<'a>,
    fingerprint: String,
    from: &'a str,
    /// The record the model was shown.
    seen: State,
    /// Something was cleared, dropped or switched since then: that wins over learning.
    stale: bool,
    settings: &'a Settings,
    now: u64,
}

impl Answer<'_> {
    fn origin<'a>(&'a self, quote: &'a str) -> Origin<'a> {
        Origin {
            from: self.from,
            quote,
            message: &self.fingerprint,
        }
    }

    /// The sentences a note rests on, no longer than a note: a message may have no full stop at all.
    fn quote(&self, place: (usize, usize)) -> String {
        let sentences = self.message.widened(place);
        match sentences.char_indices().nth(self.settings.limits.text) {
            // A secret beyond the cut is still a reason to refuse, so it stays for the check.
            Some((end, _)) if !secret(sentences) => [&sentences[..end], "…"].concat(),
            _ => sentences.to_owned(),
        }
    }

    /// Check one proposal of the model against the message and the record, then make it.
    fn take(&self, state: &mut State, proposal: &Value) -> Result<Change, Code> {
        if self.stale {
            return Err("stale");
        }
        let word = |key| optional_string(proposal, key).map_err(|_| "shape");
        let required = |key| string(proposal, key).map_err(|_| "shape");
        let operation = Operation::named(required("do")?).ok_or("shape")?;
        let places = self.message.find(required("quote")?);
        if places.is_empty() {
            return Err("quote");
        }
        // The note named by `id`, if it still says what the model saw.
        let named = |state: &State| {
            let id = number(proposal, "id").map_err(|_| "shape")?;
            let seen = self.seen.note(id).ok_or("id")?;
            let index = state.position(id).ok_or("id")?;
            if state.notes[index].text != seen.text {
                return Err("id");
            }
            Ok(index)
        };
        if operation == Operation::Remove {
            let index = named(state)?;
            return Ok(remove(state, index, self.now, &self.fingerprint));
        }
        let draft = Draft {
            text: required("text")?,
            group: word("group")?,
            person: word("person")?,
        };
        // A sentence that asks to forget is no ground for keeping anything.
        let place = places
            .into_iter()
            .find(|place| !self.message.asks_to_forget(*place))
            .ok_or("quote")?;
        let quote = self.quote(place);
        let origin = self.origin(&quote);
        let index = match operation {
            Operation::Replace => Some(named(state)?),
            _ => None,
        };
        if state.is_forgotten(&self.fingerprint) {
            return Err("forgotten");
        }
        match index {
            Some(index) => replace(state, self.settings, self.now, index, draft, origin),
            None => add(state, self.settings, self.now, draft, origin),
        }
    }

    /// Whether the proposal rests on the sentence with this number.
    fn rests_on(&self, proposal: &Value, sentence: usize) -> bool {
        let quote = optional_string(proposal, "quote").unwrap_or("");
        self.message
            .find(quote)
            .iter()
            .any(|(first, last)| (*first..=*last).contains(&sentence))
    }

    /// The person asked to remember and the model did not: keep their own sentence.
    fn keep(&self, state: &mut State, sentence: usize, rest: &str) -> Result<Change, Code> {
        if self.stale {
            return Err("stale");
        }
        if state.is_forgotten(&self.fingerprint) {
            return Err("forgotten");
        }
        let draft = Draft {
            text: rest,
            group: "",
            person: "",
        };
        let quote = self.quote((sentence, sentence));
        let origin = self.origin(&quote);
        add(state, self.settings, self.now, draft, origin)
    }
}

fn refusal(key: &'static str, value: u64, reason: Code) -> Value {
    object([(key, value.into()), ("reason", reason.into())])
}

fn apply(state: &mut State, input: &Value, settings: &Settings, now: u64) -> Result<Fields, Code> {
    let message = string(input, "message")?;
    let reply = string(input, "answer")?;
    let seen = State::parse(Some(input.get("seen").ok_or("input")?))?;
    let from = optional_string(input, "from")?;
    let parsed = json::first_object(reply).ok_or("answer")?;
    let proposals = parsed.get("changes").and_then(Value::as_array);
    let proposals = proposals.ok_or("answer")?;
    let answer = Answer {
        message: Message::new(message),
        fingerprint: fingerprint(message),
        from,
        stale: seen.epoch != state.epoch,
        seen,
        settings,
        now,
    };

    let mut changes = Vec::new();
    let mut refused = Vec::new();
    if answer.stale || state.on {
        let asked_to_keep = answer.message.to_remember();
        // The model did propose what was asked, and it is there already.
        let mut there_already = false;
        for (index, proposal) in proposals.iter().enumerate() {
            match answer.take(state, proposal) {
                Ok(change) => changes.push(change),
                Err(reason) => {
                    there_already |= reason == "known"
                        && asked_to_keep
                            .is_some_and(|(sentence, _)| answer.rests_on(proposal, sentence));
                    refused.push(refusal("index", index as u64, reason));
                }
            }
        }
        if let Some((sentence, rest)) = asked_to_keep
            && changes.is_empty()
            && !there_already
        {
            match answer.keep(state, sentence, rest) {
                Ok(change) => changes.push(change),
                Err(reason) => refused.push(refusal("index", proposals.len() as u64, reason)),
            }
        }
    }
    Ok(vec![
        changes_field("changes", &changes),
        ("refused", Value::Arr(refused)),
        ("asked", answer.message.asked().map(Asked::name).into()),
    ])
}

/// Take back one change of the log.
fn undo_one(state: &mut State, n: u64, limit: usize) -> Result<Change, Code> {
    let at = state.log.iter().position(|entry| entry.n == n);
    let at = at.ok_or("gone")?;
    let entry = state.log[at].clone();
    let index = state.position(entry.id);
    // The note is still as this change left it.
    let untouched = || {
        let expected = changed_at(entry.at, entry.previous.as_ref());
        index
            .filter(|index| state.notes[*index].changed == expected)
            .ok_or("changed")
    };
    let undone = match (entry.operation, &entry.previous) {
        (Operation::Add, _) => {
            let index = untouched()?;
            state.notes.remove(index)
        }
        (Operation::Replace, Some(previous)) => {
            let index = untouched()?;
            std::mem::replace(&mut state.notes[index], previous.clone())
        }
        (Operation::Remove, Some(previous)) if index.is_none() => {
            if state.notes.len() >= limit {
                return Err("full");
            }
            state.insert(previous.clone());
            previous.clone()
        }
        _ => return Err("changed"),
    };
    if !entry.message.is_empty() {
        state.forget(&entry.message);
    } else if entry.operation == Operation::Remove {
        state.unforget(&undone.message);
    }
    state.log.remove(at);
    Ok(Change::new(n, entry.operation, &undone, entry.by()))
}

fn undo(state: &mut State, input: &Value, settings: &Settings) -> Result<Fields, Code> {
    let mut numbers = list(input, "n")?
        .iter()
        .map(|item| item.as_number().ok_or("input"))
        .collect::<Result<Vec<u64>, Code>>()?;
    // The newest first: an older change cannot be undone while a newer one stands on it.
    numbers.sort_unstable();
    numbers.dedup();
    let mut undone = Vec::new();
    let mut refused = Vec::new();
    for n in numbers.into_iter().rev() {
        match undo_one(state, n, settings.limits.notes) {
            Ok(change) => undone.push(change),
            Err(reason) => refused.push(refusal("n", n, reason)),
        }
    }
    Ok(vec![
        changes_field("undone", &undone),
        ("refused", Value::Arr(refused)),
    ])
}

/// Take out everything that came from these conversations, for good.
fn drop_conversations(state: &mut State, input: &Value, now: u64) -> Result<Fields, Code> {
    let mut conversations = Vec::new();
    for item in list(input, "from")? {
        conversations.push(item.as_str().ok_or("input")?);
    }
    // Notes written by hand have the empty id, and they stay.
    let dropped = |from: &str| !from.is_empty() && conversations.contains(&from);
    let forget_before = |note: &mut Note| {
        if dropped(&note.before_from) {
            note.before = None;
            note.before_from.clear();
        }
    };

    let notes = std::mem::take(&mut state.notes);
    let (gone, kept): (Vec<Note>, Vec<Note>) =
        notes.into_iter().partition(|note| dropped(&note.from));
    state.notes = kept;
    state.log.retain(|entry| {
        let old = entry.previous.as_ref();
        !gone.iter().any(|note| note.id == entry.id) && !old.is_some_and(|old| dropped(&old.from))
    });
    let old = state
        .log
        .iter_mut()
        .filter_map(|entry| entry.previous.as_mut());
    state.notes.iter_mut().chain(old).for_each(forget_before);
    state.next_epoch();
    state.prune(now);

    let changes: Vec<Change> = gone
        .iter()
        .map(|note| Change::new(state.take_number(), Operation::Remove, note, By::User))
        .collect();
    Ok(vec![changes_field("changes", &changes)])
}

/// Run an operation on the record and give the record back with when it is next due.
pub fn run(operation: &str, input: &Value) -> Result<Fields, Code> {
    let now = now(input)?;
    let mut state = State::parse(input.get("state"))?;
    let pruned = state.prune(now);
    let settings = Settings::parse(input)?;
    let mut fields = match operation {
        "apply" => apply(&mut state, input, &settings, now)?,
        "add" => {
            // The reply to `sort`, when there is one, says where the note belongs.
            let place = match input.get("answer") {
                None | Some(Value::Null) => None,
                Some(_) => Some(json::first_object(string(input, "answer")?).ok_or("answer")?),
            };
            let word = |key| match &place {
                // A word of the model that is not a string is no word.
                Some(place) => Ok(place.get(key).and_then(Value::as_str).unwrap_or("")),
                None => optional_string(input, key),
            };
            let draft = Draft {
                text: string(input, "text")?,
                group: word("group")?,
                person: word("person")?,
            };
            let change = add(&mut state, &settings, now, draft, Origin::default())?;
            vec![changes_field("changes", &[change])]
        }
        "edit" => {
            let change = edit(&mut state, input, &settings, now)?;
            vec![changes_field("changes", &[change])]
        }
        "remove" => {
            let index = state.position(number(input, "id")?).ok_or("id")?;
            let message = state.notes[index].message.clone();
            let change = remove(&mut state, index, now, "");
            state.forget(&message);
            vec![changes_field("changes", &[change])]
        }
        "drop" => drop_conversations(&mut state, input, now)?,
        "clear" => {
            state.notes.clear();
            state.log.clear();
            state.forgotten.clear();
            state.next_epoch();
            Vec::new()
        }
        "undo" => undo(&mut state, input, &settings)?,
        "switch" => {
            state.on = input.get("on").and_then(Value::as_bool).ok_or("input")?;
            state.next_epoch();
            Vec::new()
        }
        "prune" => vec![("changed", pruned.into())],
        _ => return Err("input"),
    };
    fields.push(("state", state.write()));
    fields.push(("purgeAt", state.purge_at()));
    Ok(fields)
}

#[cfg(test)]
mod tests;
