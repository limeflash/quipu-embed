//! The memory core: one JSON request in, one JSON reply out. It reads no clock, no file and no
//! network and keeps nothing between calls. The calls are described in docs/DESIGN.md.

mod ask;
mod change;
#[doc(hidden)]
pub mod json;
mod recall;
mod state;
#[cfg(test)]
mod testing;
mod text;

use std::cell::RefCell;

use json::Value;

/// Why a request, or one change of it, was not done: the word the reply carries.
type Code = &'static str;
/// What a successful reply holds besides `ok`.
type Fields = Vec<(&'static str, Value)>;

/// The agreement with the wrappers. It grows only when a core and a wrapper that have the same
/// number could no longer work together: docs/DESIGN.md, "The promise".
const CONTRACT: u64 = 1;

thread_local! {
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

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

fn run(raw: &str) -> Result<Fields, Code> {
    let input = json::parse(raw).ok_or("input")?;
    match state::string(&input, "do")? {
        "version" => Ok(version()),
        "prepare" => ask::prepare(&input),
        "sort" => ask::sort(&input),
        "asks" => ask::asks(&input),
        "recall" => recall::recall(&input),
        operation => change::run(operation, &input),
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

/// A buffer of `len` bytes for the request. `qe_call` takes it back.
#[unsafe(no_mangle)]
pub extern "C" fn qe_alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast()
}

/// Answer the request in the buffer and give the length of the reply, which `qe_out` points to.
///
/// # Safety
/// `ptr` must come from `qe_alloc(len)` with this same `len` and must not have been used before.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qe_call(ptr: *mut u8, len: usize) -> usize {
    // SAFETY: by the contract above this is the boxed slice of `len` bytes that `qe_alloc`
    // let go of, and nobody else owns it. A zero length gives a dangling, aligned pointer,
    // which is what an empty box holds.
    let input = unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) };
    // Bytes that are not text are answered like any other request that is not JSON.
    let output = call(std::str::from_utf8(&input).unwrap_or(""));
    OUT.with(|slot| {
        let mut slot = slot.borrow_mut();
        *slot = output.into_bytes();
        slot.len()
    })
}

/// The reply of the latest `qe_call` on this thread, valid until the next one.
#[unsafe(no_mangle)]
pub extern "C" fn qe_out() -> *const u8 {
    OUT.with(|slot| slot.borrow().as_ptr())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Memory, error};

    fn through_the_abi(request: &[u8]) -> String {
        let pointer = qe_alloc(request.len());
        // SAFETY: `qe_alloc` gave a buffer of exactly this length.
        unsafe { std::ptr::copy_nonoverlapping(request.as_ptr(), pointer, request.len()) };
        // SAFETY: the pointer and the length are the ones just allocated, used once.
        let len = unsafe { qe_call(pointer, request.len()) };
        // SAFETY: the reply stays where `qe_out` says until the next call on this thread.
        let reply = unsafe { std::slice::from_raw_parts(qe_out(), len) };
        String::from_utf8(reply.to_vec()).unwrap()
    }

    #[test]
    fn the_abi_answers_like_call() {
        let request = r#"{"do":"asks","message":"Запомни: я читаю стихи"}"#;
        assert_eq!(through_the_abi(request.as_bytes()), call(request));
        assert_eq!(through_the_abi(b""), r#"{"ok":false,"error":"input"}"#);
        assert_eq!(through_the_abi(&[0xff]), r#"{"ok":false,"error":"input"}"#);
    }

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
