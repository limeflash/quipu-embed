//! Memory for the assistant inside an app.
//!
//! A program in Rust uses [`Memory`] over its own [`Store`]; `examples/assistant.rs` shows it whole.
//!
//! Beneath it is the core: one JSON request in, one JSON reply out ([`call`]). The core reads no
//! clock, no file and no network and keeps nothing between calls. Everything here is described in
//! docs/DESIGN.md.

mod ask;
mod change;
#[cfg(test)]
mod fixture;
#[doc(hidden)]
pub mod json;
// The .wasm needs none of this, and its target has no clock.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
mod memory;
mod recall;
mod state;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod testing;
mod text;

use json::Value;

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub use memory::*;

/// Why a request, or one change of it, was not done: the word the reply carries.
type Reason = &'static str;
/// What a successful reply holds besides `ok`.
type Fields = Vec<(&'static str, Value)>;

/// The agreement with the wrappers. It grows only when a core and a wrapper that have the same
/// number could no longer work together: docs/DESIGN.md, "The promise".
const CONTRACT: u64 = 1;

/// Answer one request. It never panics: a bad request gives a reply that says so.
pub fn call(input: &str) -> String {
    let result = std::panic::catch_unwind(|| run(input)).unwrap_or(Err("input"));
    let fields = match result {
        Ok(mut fields) => {
            fields.insert(0, ("ok", true.into()));
            fields
        }
        Err(code) => vec![("ok", false.into()), ("error", code.into())],
    };
    json::to_string(&json::object(fields))
}

fn run(raw: &str) -> Result<Fields, Reason> {
    let input = json::parse(raw).ok_or("input")?;
    answer(&input)
}

fn answer(input: &Value) -> Result<Fields, Reason> {
    match state::string(input, "do")? {
        "version" => Ok(version()),
        "prepare" => ask::prepare(input),
        "sort" => ask::sort(input),
        "asks" => ask::asks(input),
        "recall" => recall::recall(input),
        operation => change::run(operation, input),
    }
}

/// What this core is and what it understands. This reply stays the same in every contract, or a
/// wrapper could not tell that a core does not fit it.
fn version() -> Fields {
    let reads = state::READS.iter().map(|&format| format.into());
    vec![
        ("version", env!("CARGO_PKG_VERSION").into()),
        ("contract", CONTRACT.into()),
        ("reads", Value::Arr(reads.collect())),
        ("writes", state::WRITES.into()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{Memory, error};

    #[test]
    fn version_comes_from_the_manifest() {
        assert_eq!(
            call(r#"{"do":"version","state":{"v":999}}"#),
            format!(
                r#"{{"ok":true,"version":"{}","contract":1,"reads":[1],"writes":1}}"#,
                env!("CARGO_PKG_VERSION")
            )
        );
    }

    #[test]
    fn requests_that_are_not_understood() {
        for request in [
            "",
            "[]",
            "null",
            "{}",
            r#"{"do":3}"#,
            r#"{"do":"other"}"#,
            r#"{"do":"add","text":"a","now":-1}"#,
            r#"{"do":"add","text":"a","now":1.5}"#,
            r#"{"do":"add","text":"a","now":1e999}"#,
            r#"{"do":"add","text":"a","now":9007199254740992}"#,
            r#"{"do":"recall","message":"a","limits":1}"#,
            r#"{"do":"recall","message":"a","limits":{"block":"big"}}"#,
        ] {
            assert_eq!(error(request), "input", "{request}");
        }
    }

    /// A small deterministic generator: the same inputs on every run and machine.
    fn next(seed: &mut u64) -> usize {
        *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (*seed >> 33) as usize
    }

    #[test]
    fn mutated_requests_never_panic() {
        let mut memory = Memory::new();
        memory.settings =
            r#""rules":{"groups":[{"id":"taste","about":"films"}],"fallback":"taste"},
            "people":[{"id":"u7","name":"Ann"}]"#
                .to_owned();
        memory.add("Любит старые вестерны");
        memory.learn(
            "Теперь я люблю драмы. Ещё у меня есть сервер в кладовке.",
            r#"{"do":"add","text":"Любит драмы","quote":"люблю драмы","person":"u7"},
               {"do":"add","text":"Держит сервер в кладовке","quote":"сервер в кладовке"},
               {"do":"replace","id":1,"text":"Разлюбил вестерны","quote":"теперь"}"#,
        );
        memory.call("remove", r#""id":2"#);
        assert_eq!(
            memory.texts(),
            ["Разлюбил вестерны", "Держит сервер в кладовке"]
        );

        let state = json::to_string(&memory.state);
        let message = "Запомни, что я смотрю кино по пятницам. Забудь про вестерны!";
        let answer = r#"{\"changes\":[{\"do\":\"replace\",\"id\":1,\"text\":\"Кино по пятницам\",\"quote\":\"по пятницам\"},{\"do\":\"remove\",\"id\":3,\"quote\":\"про вестерны\"}]}"#;
        let requests = [
            (
                "prepare",
                format!(r#""message":"{message}","before":"Хорошо.""#),
            ),
            (
                "apply",
                format!(r#""message":"{message}","answer":"{answer}","seen":{state},"from":"c2""#),
            ),
            (
                "recall",
                r#""message":"Что посмотреть из вестернов?""#.to_owned(),
            ),
            ("sort", r#""text":"Любит мюзиклы""#.to_owned()),
            (
                "add",
                r#""text":"Любит мюзиклы","answer":"{\"group\":\"taste\",\"person\":\"u7\"}""#
                    .to_owned(),
            ),
            (
                "import",
                r#""notes":[{"text":"Любит мюзиклы","group":"taste","person":"u7","created":1500},
                    {"text":"Читает стихи"}]"#
                    .to_owned(),
            ),
            (
                "edit",
                r#""id":1,"text":"Любит вестерны","group":"taste""#.to_owned(),
            ),
            ("remove", r#""id":1"#.to_owned()),
            ("drop", r#""from":["c1",""]"#.to_owned()),
            ("clear", r#""x":0"#.to_owned()),
            ("undo", r#""n":[5,4,3,2,1]"#.to_owned()),
            ("switch", r#""on":false"#.to_owned()),
            ("prune", r#""x":0"#.to_owned()),
            ("asks", format!(r#""message":"{message}""#)),
        ];
        let pieces = [
            "-1",
            "0",
            "1.5",
            "1e99",
            "18446744073709551616",
            "9007199254740991",
            "null",
            "true",
            "{}",
            "[]",
            "\"",
            "\\",
            ",",
            ":",
            "{",
            "}",
            "[",
            "]",
            "<",
            ".",
            "?",
            "\\n",
            "ё",
            "…",
            "İ",
            " ",
        ];
        let mut seed = 42;
        let mut accepted = 0;
        for (operation, fields) in &requests {
            let request = format!(
                r#"{{"do":"{operation}","state":{state},"now":2000,"limits":{{"notes":5,"text":100,"block":200}},{},{fields}}}"#,
                memory.settings
            );
            let reply = json::parse(&call(&request)).unwrap();
            assert_eq!(
                reply.get("ok"),
                Some(&true.into()),
                "{operation}: {reply:?}"
            );
            for _ in 0..1500 {
                let mut bytes = request.clone().into_bytes();
                for _ in 0..1 + next(&mut seed) % 3 {
                    let at = next(&mut seed) % bytes.len();
                    let piece = pieces[next(&mut seed) % pieces.len()].bytes();
                    match next(&mut seed) % 4 {
                        0 => bytes[at] = next(&mut seed) as u8,
                        1 => drop(bytes.splice(at..at, piece)),
                        2 => drop(bytes.splice(at..(at + 6).min(bytes.len()), piece)),
                        _ => {
                            drop(bytes.drain(at..(at + 1 + next(&mut seed) % 20).min(bytes.len())))
                        }
                    }
                }
                let input = String::from_utf8_lossy(&bytes);
                // Ask the core itself too: `call` would hide a panic behind a reply.
                let done = run(&input).is_ok();
                let reply = json::parse(&call(&input)).expect("a reply is JSON");
                assert_eq!(reply.get("ok"), Some(&done.into()), "{input}");
                accepted += u32::from(done);
            }
        }
        // Enough of them must still be understood to reach past the reading of the request.
        assert!(accepted > 2000, "{accepted}");
    }
}
