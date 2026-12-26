//! The cases in cases.json, which wrappers in other languages run as well: each `in` is one
//! request, and the reply must be the same JSON as `out`, whatever the order of the keys.

use quipu_embed::json::{self, Value};

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Obj(a), Value::Obj(b)) => {
            a.len() == b.len()
                && a.iter().all(|(key, value)| {
                    b.iter()
                        .any(|(other, found)| other == key && same(value, found))
                })
        }
        (Value::Arr(a), Value::Arr(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        _ => a == b,
    }
}

#[test]
fn shared_cases() {
    let file = json::parse(include_str!("cases.json")).expect("cases.json is JSON");
    let cases = file.as_array().expect("cases.json is a list");
    assert!(!cases.is_empty());
    for case in cases {
        let part = |key| case.get(key).unwrap_or_else(|| panic!("no {key}"));
        let name = part("name").as_str().expect("a name");
        let reply = quipu_embed::call(&json::to_string(part("in")));
        let expected = part("out");
        assert!(
            same(&json::parse(&reply).unwrap(), expected),
            "{name}\n got: {reply}\nwant: {}",
            json::to_string(expected)
        );
    }
}
