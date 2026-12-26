//! The priority class of the programs the encoder starts.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetPriorityClass, HIGH_PRIORITY_CLASS,
};

/// The creation flag that starts a program at this process's priority class where
/// that is raised, else none: Windows starts a program at Normal whatever its
/// parent's class above that.
pub(crate) fn raised() -> u32 {
    // SAFETY: reads the class through this process's pseudo handle, which is always
    // valid and needs no closing.
    let class = unsafe { GetPriorityClass(GetCurrentProcess()) };
    [ABOVE_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS]
        .into_iter()
        .map(|c| c.0)
        .find(|c| *c == class)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Threading::{NORMAL_PRIORITY_CLASS, SetPriorityClass};

    #[test]
    fn a_raised_class_is_handed_on_and_normal_is_not() {
        for (class, handed) in [
            (ABOVE_NORMAL_PRIORITY_CLASS, ABOVE_NORMAL_PRIORITY_CLASS.0),
            (HIGH_PRIORITY_CLASS, HIGH_PRIORITY_CLASS.0),
            (NORMAL_PRIORITY_CLASS, 0),
        ] {
            // SAFETY: sets this test process's own class, through its pseudo handle.
            unsafe { SetPriorityClass(GetCurrentProcess(), class) }.expect("class set");
            assert_eq!(raised(), handed);
        }
    }
}
