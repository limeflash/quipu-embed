//! Minimal JSON: text into a tree and a tree into text.
//!
//! Written here because the project takes no crates. It accepts standard JSON only, bounds the
//! nesting depth and never panics: requests and model replies are not trusted.

/// The largest whole number that JavaScript keeps exactly; no id or time goes past it.
pub const MAX_NUMBER: u64 = 9_007_199_254_740_991;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    /// A whole number from 0, the only kind the core has a use for.
    Int(u64),
    /// Any other number, kept as written: this spares the code that reads and prints fractions.
    Number(String),
    Str(String),
    Arr(Vec<Value>),
    /// Key order is kept; lookups are linear, which is fine for small objects.
    Obj(Vec<(String, Value)>),
}

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(members) => members.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Arr(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// A whole number from 0 to `MAX_NUMBER`.
    pub fn as_number(&self) -> Option<u64> {
        match self {
            Value::Int(number) if *number <= MAX_NUMBER => Some(*number),
            _ => None,
        }
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Value {
        Value::Bool(value)
    }
}

impl From<u64> for Value {
    fn from(number: u64) -> Value {
        Value::Int(number)
    }
}

impl From<&str> for Value {
    fn from(text: &str) -> Value {
        Value::Str(text.to_owned())
    }
}

impl From<String> for Value {
    fn from(text: String) -> Value {
        Value::Str(text)
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(value: Option<T>) -> Value {
        value.map_or(Value::Null, Into::into)
    }
}

pub fn object(members: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let members = members.into_iter();
    Value::Obj(members.map(|(k, v)| (k.to_owned(), v)).collect())
}

const MAX_DEPTH: usize = 128;

pub fn parse(text: &str) -> Option<Value> {
    let mut parser = Parser { text, pos: 0 };
    let value = parser.value(0)?;
    parser.skip_ws();
    (parser.pos == text.len()).then_some(value)
}

/// The first complete JSON object in a model reply. Fences, words before it and anything after
/// it are ignored.
pub fn first_object(reply: &str) -> Option<Value> {
    let start = reply.find('{')?;
    let mut parser = Parser {
        text: reply,
        pos: start,
    };
    parser.value(0)
}

struct Parser<'a> {
    text: &'a str,
    pos: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    /// Step over `byte` if it is next.
    fn eat(&mut self, byte: u8) -> bool {
        let next = self.peek() == Some(byte);
        self.pos += usize::from(next);
        next
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.pos += 1;
        }
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.skip_ws();
        match self.peek()? {
            b'{' => self.object(depth),
            b'[' => self.array(depth),
            b'"' => self.string().map(Value::Str),
            b't' => self.literal("true", Value::Bool(true)),
            b'f' => self.literal("false", Value::Bool(false)),
            b'n' => self.literal("null", Value::Null),
            b'-' | b'0'..=b'9' => self.number(),
            _ => None,
        }
    }

    fn literal(&mut self, word: &str, value: Value) -> Option<Value> {
        self.text.get(self.pos..)?.starts_with(word).then(|| {
            self.pos += word.len();
            value
        })
    }

    fn digits(&mut self) -> Option<usize> {
        let start = self.pos;
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.pos += 1;
        }
        (self.pos > start).then_some(self.pos - start)
    }

    fn number(&mut self) -> Option<Value> {
        let start = self.pos;
        let negative = self.eat(b'-');
        let leading_zero = self.peek() == Some(b'0');
        if self.digits()? > 1 && leading_zero {
            return None;
        }
        let mut whole = !negative;
        if self.eat(b'.') {
            self.digits()?;
            whole = false;
        }
        if self.eat(b'e') || self.eat(b'E') {
            let _sign = self.eat(b'+') || self.eat(b'-');
            self.digits()?;
            whole = false;
        }
        let written = &self.text[start..self.pos];
        let number = written.parse().ok().filter(|_| whole);
        Some(number.map_or_else(|| Value::Number(written.to_owned()), Value::Int))
    }

    fn string(&mut self) -> Option<String> {
        if !self.eat(b'"') {
            return None;
        }
        let mut out = String::new();
        loop {
            let run = self.pos;
            while self
                .peek()
                .is_some_and(|c| c != b'"' && c != b'\\' && c >= 0x20)
            {
                self.pos += 1;
            }
            // `run..pos` starts and ends next to ASCII bytes, so it is a valid slice.
            out.push_str(&self.text[run..self.pos]);
            if self.eat(b'"') {
                return Some(out);
            }
            if !self.eat(b'\\') {
                return None;
            }
            self.escape(&mut out)?;
        }
    }

    fn escape(&mut self, out: &mut String) -> Option<()> {
        let c = self.peek()?;
        self.pos += 1;
        out.push(match c {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => char::from_u32(self.code_point()?).unwrap_or('\u{FFFD}'),
            _ => return None,
        });
        Some(())
    }

    /// The code after `\u`, joined with the second half of a surrogate pair.
    fn code_point(&mut self) -> Option<u32> {
        let first = self.hex4()?;
        if !(0xD800..0xDC00).contains(&first) {
            return Some(first);
        }
        let save = self.pos;
        if self.eat(b'\\') && self.eat(b'u') {
            let second = self.hex4()?;
            if (0xDC00..0xE000).contains(&second) {
                return Some(0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00));
            }
        }
        self.pos = save;
        Some(0xFFFD)
    }

    fn hex4(&mut self) -> Option<u32> {
        let digits = self.text.as_bytes().get(self.pos..self.pos + 4)?;
        let code = digits
            .iter()
            .try_fold(0, |code, &d| Some(code * 16 + (d as char).to_digit(16)?))?;
        self.pos += 4;
        Some(code)
    }

    fn array(&mut self, depth: usize) -> Option<Value> {
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.eat(b']') {
            return Some(Value::Arr(items));
        }
        loop {
            items.push(self.value(depth + 1)?);
            self.skip_ws();
            if self.eat(b']') {
                return Some(Value::Arr(items));
            }
            if !self.eat(b',') {
                return None;
            }
        }
    }

    fn object(&mut self, depth: usize) -> Option<Value> {
        self.pos += 1;
        let mut members = Vec::new();
        self.skip_ws();
        if self.eat(b'}') {
            return Some(Value::Obj(members));
        }
        loop {
            self.skip_ws();
            let key = self.string()?;
            self.skip_ws();
            if !self.eat(b':') {
                return None;
            }
            members.push((key, self.value(depth + 1)?));
            self.skip_ws();
            if self.eat(b'}') {
                return Some(Value::Obj(members));
            }
            if !self.eat(b',') {
                return None;
            }
        }
    }
}

fn write_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => {
                out.push_str("\\u00");
                for half in [u32::from(c) >> 4, u32::from(c) & 15] {
                    out.extend(char::from_digit(half, 16));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Int(number) => out.push_str(&number.to_string()),
        Value::Number(written) => out.push_str(written),
        Value::Str(text) => write_string(text, out),
        Value::Arr(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        Value::Obj(members) => {
            out.push('{');
            for (i, (key, item)) in members.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(key, out);
                out.push(':');
                write(item, out);
            }
            out.push('}');
        }
    }
}

pub fn to_string(value: &Value) -> String {
    let mut out = String::new();
    write(value, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let src = r#"{"a":[1,0,true,false,null],"b":{"c":"x\ny"},"d":""}"#;
        let value = parse(src).unwrap();
        assert_eq!(to_string(&value), src);
        assert_eq!(
            value.get("b").and_then(|b| b.get("c")),
            Some(&"x\ny".into())
        );
    }

    #[test]
    fn only_whole_numbers_from_zero_have_a_value() {
        assert_eq!(parse("9007199254740991"), Some(Value::Int(MAX_NUMBER)));
        for other in ["-1", "1.5", "1e3", "2E-2", "-0", "18446744073709551616"] {
            assert_eq!(
                parse(other),
                Some(Value::Number(other.to_owned())),
                "{other}"
            );
        }
        assert_eq!(parse("9007199254740992").unwrap().as_number(), None);
    }

    #[test]
    fn unicode_and_escapes() {
        let value = parse(r#""пароль \u00e9 \ud83d\ude00 \ud83d x""#).unwrap();
        assert_eq!(value.as_str(), Some("пароль é 😀 \u{FFFD} x"));
        assert_eq!(to_string(&"a\"b\\c\u{1f}".into()), r#""a\"b\\c\u001f""#);
    }

    #[test]
    fn rejects_malformed() {
        for bad in [
            "",
            "{",
            "[1,]",
            "{\"a\"}",
            "{a:1}",
            "tru",
            "\"abc",
            "1 2",
            "{\"a\":1,}",
            "-",
            "1.",
            "01",
            "1e",
            "\"\\x\"",
            "\"\n\"",
        ] {
            assert!(parse(bad).is_none(), "accepted {bad:?}");
        }
    }

    #[test]
    fn depth_is_bounded() {
        assert!(parse(&"[".repeat(100_000)).is_none());
    }

    #[test]
    fn the_first_object_is_taken_whatever_surrounds_it() {
        let reply = "Sure:\n```json\n{\"a\": {\"b\": \"} not the end {\"}}\n```\nAlso {this} and {\"c\": 1}";
        let found = first_object(reply).unwrap();
        assert_eq!(to_string(&found), r#"{"a":{"b":"} not the end {"}}"#);
        assert!(first_object("{\"a\": 1").is_none());
        assert!(first_object("nothing here").is_none());
    }
}
