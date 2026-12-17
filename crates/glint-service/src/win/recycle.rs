//! Moving clips to the Recycle Bin, never further. `IFileOperation`
//! recycles, and a progress sink refuses any item the shell would delete for good:
//! on a drive without a Recycle Bin, or a file too big for it. The first refusal
//! stops the rest (`FOFX_EARLYFAILURE`), and a clip's video goes first, so a refused
//! video keeps every companion beside it.
//!
//! `IFileOperation` needs a single-threaded apartment, so each call runs on a short
//! thread of its own.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::cell::Cell;
use std::path::PathBuf;

use windows::Win32::Foundation::E_ABORT;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::UI::Shell::{
    FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOFX_EARLYFAILURE,
    FOFX_RECYCLEONDELETE, FileOperation, IFileOperation, IFileOperationProgressSink,
    IFileOperationProgressSink_Impl, IShellItem, SHCreateItemFromParsingName,
    TSF_DELETE_RECYCLE_IF_POSSIBLE,
};
use windows::core::{HRESULT, HSTRING, PCWSTR, Ref};
use windows_core::AsImpl;

/// Refuses deletes the Recycle Bin cannot take.
#[windows_core::implement(IFileOperationProgressSink)]
struct Guard {
    refused: Cell<u32>,
}

impl IFileOperationProgressSink_Impl for Guard_Impl {
    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _hr: HRESULT) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(
        &self,
        _f: u32,
        _i: Ref<IShellItem>,
        _n: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _f: u32,
        _i: Ref<IShellItem>,
        _n: &PCWSTR,
        _hr: HRESULT,
        _c: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _f: u32,
        _i: Ref<IShellItem>,
        _d: Ref<IShellItem>,
        _n: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _f: u32,
        _i: Ref<IShellItem>,
        _d: Ref<IShellItem>,
        _n: &PCWSTR,
        _hr: HRESULT,
        _c: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _f: u32,
        _i: Ref<IShellItem>,
        _d: Ref<IShellItem>,
        _n: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _f: u32,
        _i: Ref<IShellItem>,
        _d: Ref<IShellItem>,
        _n: &PCWSTR,
        _hr: HRESULT,
        _c: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreDeleteItem(&self, flags: u32, _item: Ref<IShellItem>) -> windows::core::Result<()> {
        // Without this flag the shell would delete the item for good: refuse.
        if flags & (TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32) == 0 {
            self.refused.set(self.refused.get() + 1);
            return Err(E_ABORT.into());
        }
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        _f: u32,
        _i: Ref<IShellItem>,
        _hr: HRESULT,
        _c: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _f: u32, _d: Ref<IShellItem>, _n: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _f: u32,
        _d: Ref<IShellItem>,
        _n: &PCWSTR,
        _t: &PCWSTR,
        _a: u32,
        _hr: HRESULT,
        _c: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _total: u32, _done: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
}

/// Moves `paths` to the Recycle Bin, in order, or says why not.
pub fn recycle(paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    let paths = paths.to_vec();
    std::thread::Builder::new()
        .name("glint-recycle".into())
        .spawn(move || run(&paths))
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|_| "the recycle thread failed".to_owned())?
}

fn run(paths: &[PathBuf]) -> Result<(), String> {
    // SAFETY: this thread's own apartment, left at the end of the call.
    let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let result = operate(paths);
    if init.is_ok() {
        // SAFETY: balances the successful CoInitializeEx above, on the same thread.
        unsafe { CoUninitialize() };
    }
    result
}

fn operate(paths: &[PathBuf]) -> Result<(), String> {
    let text = |e: windows::core::Error| e.to_string();
    // SAFETY: a fresh in-process FileOperation object on an STA thread.
    let op: IFileOperation =
        unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_ALL) }.map_err(text)?;
    let guard: IFileOperationProgressSink = Guard {
        refused: Cell::new(0),
    }
    .into();
    // SAFETY: valid flags; the sink lives until the operation is done.
    unsafe {
        op.SetOperationFlags(
            FOF_ALLOWUNDO
                | FOF_NOCONFIRMATION
                | FOF_SILENT
                | FOF_NOERRORUI
                | FOFX_RECYCLEONDELETE
                | FOFX_EARLYFAILURE,
        )
        .map_err(text)?;
        op.Advise(&guard).map_err(text)?;
    }
    for path in paths {
        let name = HSTRING::from(path.as_os_str());
        // SAFETY: an absolute path; the item lives until the operation is done.
        let item: IShellItem = unsafe { SHCreateItemFromParsingName(&name, None) }.map_err(text)?;
        // SAFETY: queues one delete; nothing happens before PerformOperations.
        unsafe { op.DeleteItem(&item, None) }.map_err(text)?;
    }
    // SAFETY: runs the queued deletes, calling the sink on this thread.
    let performed = unsafe { op.PerformOperations() };
    // SAFETY: a plain query after the operation.
    let aborted = unsafe { op.GetAnyOperationsAborted() }
        .map(|b| b.as_bool())
        .unwrap_or(true);
    // SAFETY: the sink object behind `guard` is the Guard made above.
    let refused = unsafe { guard.as_impl() }.refused.get();
    if refused > 0 {
        return Err(format!(
            "{refused} file(s) would have been deleted for good (no Recycle Bin there); left in place"
        ));
    }
    performed.map_err(text)?;
    if aborted {
        return Err("the Recycle Bin operation was stopped".into());
    }
    Ok(())
}
