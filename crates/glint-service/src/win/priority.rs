//! The service's priority on the processor and the graphics card.
//!
//! The processor's is the process's priority class. The graphics card's is the
//! process's scheduling class, which orders its work on the card against every
//! other process's, the game's included. Neither needs administrator rights at
//! these classes. Below them, Windows' power throttling (efficiency mode) is let
//! off while Glint runs raised, so a laptop never slows capture to save power.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use glint_core::config::Priority;
use glint_encode::fine_timer::unthrottled;
use glint_encode::x264_plan::Tool;
use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_SCHEDULINGPRIORITYCLASS, D3DKMT_SCHEDULINGPRIORITYCLASS_ABOVE_NORMAL,
    D3DKMT_SCHEDULINGPRIORITYCLASS_HIGH, D3DKMT_SCHEDULINGPRIORITYCLASS_NORMAL,
    D3DKMTGetProcessSchedulingPriorityClass, D3DKMTSetProcessSchedulingPriorityClass,
};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetCurrentProcessId, GetCurrentThread,
    GetPriorityClass, HIGH_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, OpenProcess,
    PROCESS_CREATION_FLAGS, PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_SET_INFORMATION,
    SetPriorityClass, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};

use super::detect::processes;

/// The classes this process holds, as Windows reads them back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Held {
    /// The processor's priority class, as `GetPriorityClass` gives it.
    processor: u32,
    /// The graphics card's scheduling class, 0 (idle) to 5 (realtime); `None`
    /// where it could not be read.
    card: Option<i32>,
}

/// Sets this process to `priority` on the processor and the graphics card, and the
/// encoder's own program where it runs as one. A step Windows refuses is logged
/// and the rest go on; capture never waits on any of it.
pub fn set(priority: Priority) {
    let (processor, card) = classes(priority);
    // SAFETY: the pseudo handle of this process is always valid and needs no
    // closing.
    let me = unsafe { GetCurrentProcess() };
    // SAFETY: as above; the class is one of Windows' own.
    if let Err(error) = unsafe { SetPriorityClass(me, processor) } {
        tracing::warn!(%error, ?priority, "processor priority not set");
    }
    // SAFETY: as above; the class is one of the kernel's own, below realtime.
    let status = unsafe { D3DKMTSetProcessSchedulingPriorityClass(me, card) };
    if status.is_err() {
        tracing::warn!(status = status.0, ?priority, "graphics priority not set");
    }
    let raised = priority != Priority::Normal;
    // Raised, Glint is never slowed to save power; at Normal, Windows decides as
    // for any app.
    if let Err(error) = unthrottled(PROCESS_POWER_THROTTLING_EXECUTION_SPEED, raised) {
        tracing::warn!(%error, "power throttling not set");
    }
    encoders(processor);
    tracing::info!(?priority, held = ?held(), "priority set");
}

/// This thread goes ahead of every other program's on the processor: a frame or a sound
/// taken late is a hole in the clip, and with a game on every core it would wait its
/// turn. For the threads that take what is captured, which sleep but for a hundredth of
/// a core; whatever the process's own class is.
pub fn go_ahead() {
    // SAFETY: the pseudo handle of this thread is always valid and needs no closing.
    let set = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
    if let Err(error) = set {
        tracing::warn!(%error, "a capture thread's priority not set");
    }
}

/// The classes `priority` stands for: the processor's and the graphics card's.
fn classes(priority: Priority) -> (PROCESS_CREATION_FLAGS, D3DKMT_SCHEDULINGPRIORITYCLASS) {
    match priority {
        Priority::Normal => (NORMAL_PRIORITY_CLASS, D3DKMT_SCHEDULINGPRIORITYCLASS_NORMAL),
        Priority::AboveNormal => (
            ABOVE_NORMAL_PRIORITY_CLASS,
            D3DKMT_SCHEDULINGPRIORITYCLASS_ABOVE_NORMAL,
        ),
        Priority::High => (HIGH_PRIORITY_CLASS, D3DKMT_SCHEDULINGPRIORITYCLASS_HIGH),
    }
}

/// Gives x264, where this process started it, the same processor class: Windows
/// starts a program at Normal whatever its parent's class above that, and one
/// started later takes it from the encoder.
fn encoders(class: PROCESS_CREATION_FLAGS) {
    // SAFETY: a plain call.
    let me = unsafe { GetCurrentProcessId() };
    let ours = |exe: &str| {
        Tool::ALL
            .iter()
            .any(|tool| exe.eq_ignore_ascii_case(&format!("{}.exe", tool.stem())))
    };
    for process in processes() {
        if process.parent != me || !ours(&process.exe) {
            continue;
        }
        // SAFETY: opened with only the right to set its class, closed below.
        let Ok(handle) = (unsafe { OpenProcess(PROCESS_SET_INFORMATION, false, process.pid) })
        else {
            continue;
        };
        // SAFETY: the handle is open with the right this needs.
        if let Err(error) = unsafe { SetPriorityClass(handle, class) } {
            tracing::warn!(%error, exe = process.exe, "encoder priority not set");
        }
        // SAFETY: closes the handle opened above, once.
        let _ = unsafe { CloseHandle(handle) };
    }
}

/// The classes this process holds now.
fn held() -> Held {
    // SAFETY: the pseudo handle of this process is always valid.
    let me = unsafe { GetCurrentProcess() };
    // SAFETY: as above.
    let processor = unsafe { GetPriorityClass(me) };
    let mut card = D3DKMT_SCHEDULINGPRIORITYCLASS::default();
    // SAFETY: as above; the class is written to a local that outlives the call.
    let status = unsafe { D3DKMTGetProcessSchedulingPriorityClass(me, &mut card) };
    Held {
        processor,
        card: status.is_ok().then_some(card.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without administrator rights, as the service runs, each priority is taken
    /// on the processor and the graphics card alike, and Normal puts both back.
    #[test]
    fn each_priority_is_held_as_set() {
        for (priority, processor, card) in [
            (Priority::High, HIGH_PRIORITY_CLASS, 4),
            (Priority::AboveNormal, ABOVE_NORMAL_PRIORITY_CLASS, 3),
            (Priority::Normal, NORMAL_PRIORITY_CLASS, 2),
        ] {
            set(priority);
            assert_eq!(
                held(),
                Held {
                    processor: processor.0,
                    card: Some(card)
                },
                "{priority:?}"
            );
        }
    }
}
