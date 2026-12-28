//! A memory for the unit tests: it keeps the state between calls, as an app would.

use crate::json::{self, Value};

/// The error of a request that must fail.
pub fn error(request: &str) -> String {
    let reply = json::parse(&crate::call(request)).unwrap();
    assert_eq!(reply.get("ok"), Some(&false.into()), "{request}");
    let code = reply.get("error").and_then(Value::as_str);
    code.unwrap().to_owned()
}

/// The strings and numbers under `key` in each item of the list `list`.
pub fn column(value: &Value, list: &str, key: &str) -> Vec<String> {
    let items = value.get(list).and_then(Value::as_array).unwrap();
    items
        .iter()
        .map(|item| match item.get(key) {
            Some(Value::Str(text)) => text.clone(),
            Some(Value::Int(number)) => number.to_string(),
            other => format!("{other:?}"),
        })
        .collect()
}

/// Why the changes of a reply were refused.
pub fn reasons(reply: &Value) -> Vec<String> {
    column(reply, "refused", "reason")
}

pub fn quoted(text: &str) -> String {
    json::to_string(&text.into())
}

pub struct Memory {
    pub state: Value,
    pub now: u64,
    /// Added to every request: `rules`, `people`, `limits`.
    pub settings: String,
}

impl Memory {
    pub fn new() -> Memory {
        Memory {
            state: Value::Null,
            now: 1_000,
            settings: String::new(),
        }
    }

    /// Call the core. `fields` are the other members of the request, as JSON text. A state in
    /// the reply replaces the one kept.
    pub fn call(&mut self, operation: &str, fields: &str) -> Value {
        let mut request = format!(
            r#"{{"do":"{operation}","now":{},"state":{}"#,
            self.now,
            json::to_string(&self.state)
        );
        for part in [self.settings.as_str(), fields] {
            if !part.is_empty() {
                request.push(',');
                request.push_str(part);
            }
        }
        request.push('}');
        let reply = json::parse(&crate::call(&request)).unwrap();
        if let Some(state) = reply.get("state") {
            self.state = state.clone();
        }
        reply
    }

    pub fn add(&mut self, text: &str) -> Value {
        self.call("add", &format!(r#""text":{}"#, quoted(text)))
    }

    /// `apply` an answer with these changes, as if the model saw the state as it is now.
    pub fn learn(&mut self, message: &str, changes: &str) -> Value {
        let seen = self.state.clone();
        self.learn_seen(&seen, "c1", message, changes)
    }

    pub fn learn_seen(&mut self, seen: &Value, from: &str, message: &str, changes: &str) -> Value {
        let answer = format!(r#"{{"said":[],"changes":[{changes}]}}"#);
        let fields = format!(
            r#""message":{},"answer":{},"seen":{},"from":{}"#,
            quoted(message),
            quoted(&answer),
            json::to_string(seen),
            quoted(from)
        );
        self.call("apply", &fields)
    }

    pub fn undo(&mut self, numbers: &str) -> Value {
        self.call("undo", &format!(r#""n":[{numbers}]"#))
    }

    /// One member of every note.
    pub fn notes(&self, key: &str) -> Vec<String> {
        match self.state.get("notes") {
            Some(_) => column(&self.state, "notes", key),
            None => Vec::new(),
        }
    }

    pub fn texts(&self) -> Vec<String> {
        self.notes("text")
    }
}
