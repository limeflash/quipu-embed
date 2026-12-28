//! The WebAssembly file: the three C functions of the ABI over `quipu_embed::call`. They live in a
//! package of their own, so that no program in Rust gets them. docs/DESIGN.md, "Core calls".

use std::cell::RefCell;

use quipu_embed::call;

thread_local! {
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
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

    /// The number is one for both packages: an app reads it from the file it was given.
    #[test]
    fn the_file_says_the_version_of_its_package() {
        let reply = through_the_abi(br#"{"do":"version"}"#);
        let version = concat!(r#""version":""#, env!("CARGO_PKG_VERSION"), r#"""#);
        assert!(reply.contains(version), "{reply}");
    }
}
