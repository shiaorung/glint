//! Threads that answer. A worker that panics ends without a word, and whoever waits
//! for its answer waits for ever: an export bar that never moves, a save queue that
//! stays full. [`caught`] turns the panic into an error the worker answers with.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Runs `work`. A panic in it is logged and comes back as what it said.
///
/// What `work` was changing may be left half done, so it is for work whose results
/// are thrown away when it fails, or looked at again before they are used.
pub fn caught<T>(work: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work)).map_err(|panic| {
        let said = said(&*panic);
        tracing::error!(%said, "a worker panicked");
        said
    })
}

/// What a panic said, if it said it in words.
fn said(panic: &(dyn Any + Send)) -> String {
    let word = panic.downcast_ref::<&str>().map(|s| (*s).to_owned());
    word.or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "it panicked".into())
}

#[cfg(test)]
mod tests {
    use super::caught;

    #[test]
    fn a_panic_comes_back_as_what_it_said() {
        assert_eq!(caught(|| 7), Ok(7));
        let n = 3;
        assert_eq!(caught(|| panic!("plain")), Err::<(), _>("plain".into()));
        assert_eq!(caught(|| panic!("no {n}")), Err::<(), _>("no 3".into()));
        let odd = caught(|| std::panic::panic_any(n));
        assert_eq!(odd, Err::<(), _>("it panicked".into()));
    }
}
