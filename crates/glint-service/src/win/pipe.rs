//! The service's named pipe. Per user: the name carries the user's
//! SID, the pipe's ACL admits only that user, remote clients are rejected, and the
//! first instance is created with `FILE_FLAG_FIRST_PIPE_INSTANCE` so nobody can
//! squat the name first. Clients open it with identification-only impersonation.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::fs::File;
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::FromRawHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, LocalFree,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
    SECURITY_SQOS_PRESENT,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, WaitNamedPipeW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{HSTRING, PCWSTR, PWSTR};

use crate::ipc_server::Listener;

/// The current user's SID as text, like `S-1-5-21-...`.
pub fn user_sid() -> io::Result<String> {
    // SAFETY: standard token query. The buffer is sized by the first call; the SID
    // string is freed with LocalFree once copied.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let mut size = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut size);
        let mut buffer = vec![0u8; size as usize];
        let got = GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size,
            &mut size,
        );
        let _ = CloseHandle(token);
        got?;
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let sid = text
            .to_string()
            .map_err(|e| io::Error::other(e.to_string()));
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        sid
    }
}

/// `\\.\pipe\glint-<SID>`, or a variant for a separate instance (the self-test).
pub fn name(variant: Option<&str>) -> io::Result<String> {
    let sid = user_sid()?;
    Ok(match variant {
        Some(v) => format!(r"\\.\pipe\glint-{sid}-{v}"),
        None => format!(r"\\.\pipe\glint-{sid}"),
    })
}

/// Accepts connections on the pipe.
pub struct PipeListener {
    name: HSTRING,
    first: bool,
    descriptor: PSECURITY_DESCRIPTOR,
}

// SAFETY: the security descriptor is immutable after creation and only read by
// CreateNamedPipeW on whichever thread accepts.
unsafe impl Send for PipeListener {}

impl PipeListener {
    /// A listener for `name`, admitting only the current user.
    pub fn new(name: &str) -> io::Result<Self> {
        let sddl = HSTRING::from(format!("D:P(A;;GA;;;{})", user_sid()?));
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: a valid SDDL string; the descriptor is freed in Drop.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &sddl,
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )?;
        }
        Ok(Self {
            name: HSTRING::from(name),
            first: true,
            descriptor,
        })
    }
}

impl Drop for PipeListener {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.descriptor.0)));
        }
    }
}

impl Listener for PipeListener {
    type Conn = File;

    fn accept(&mut self) -> io::Result<File> {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.descriptor.0,
            bInheritHandle: false.into(),
        };
        let mut open_mode = PIPE_ACCESS_DUPLEX;
        if self.first {
            open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        // SAFETY: valid name and attributes for the call; the handle is owned by the
        // returned File, or closed on failure.
        unsafe {
            let handle = CreateNamedPipeW(
                &self.name,
                open_mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                64 * 1024,
                64 * 1024,
                0,
                Some(&attributes),
            );
            if handle.is_invalid() {
                return Err(io::Error::last_os_error());
            }
            self.first = false;
            if let Err(error) = ConnectNamedPipe(handle, None)
                && error.code() != ERROR_PIPE_CONNECTED.to_hresult()
            {
                let _ = CloseHandle(handle);
                return Err(error.into());
            }
            Ok(File::from_raw_handle(handle.0))
        }
    }
}

/// Connects to the pipe, waiting up to `timeout` while every instance is busy.
/// `NotFound` means no service is listening.
pub fn connect(name: &str, timeout: Duration) -> io::Result<File> {
    let deadline = Instant::now() + timeout;
    let wide = HSTRING::from(name);
    loop {
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_SQOS_PRESENT.0 | SECURITY_IDENTIFICATION.0)
            .open(name);
        match opened {
            Ok(file) => return Ok(file),
            Err(error) if Instant::now() < deadline => {
                let busy = error.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32);
                if busy {
                    // SAFETY: waits on a pipe name; failure just means try again.
                    let _ = unsafe { WaitNamedPipeW(PCWSTR(wide.as_ptr()), 200) };
                } else if error.kind() == io::ErrorKind::NotFound {
                    // Between two connections the service briefly has no instance open.
                    std::thread::sleep(Duration::from_millis(20));
                } else {
                    return Err(error);
                }
            }
            Err(error) => return Err(error),
        }
    }
}
