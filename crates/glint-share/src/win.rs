//! The Windows calls behind sharing: the clipboard, Explorer, Credential Manager
//! and WinHTTP. Each takes bytes made by the pure modules and hands them over.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Foundation::{ERROR_NOT_FOUND, GlobalFree, HANDLE, HWND};
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_CONTENT_LENGTH,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    WinHttpWriteData,
};
use windows::Win32::Security::Credentials::{
    CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
    CredReadW, CredWriteW,
};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize, IDataObject,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{
    self as ole, CF_HDROP, CF_UNICODETEXT, OleInitialize, OleUninitialize,
};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, ILCreateFromPathW, ILFree, SHCreateShellItemArrayFromIDLists, SHDoDragDrop,
    SHOpenFolderAndSelectItems,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::ShareError;
use crate::clipboard::{DROPEFFECT_COPY, drop_files};
use crate::http::Url;

fn failed(what: &str) -> impl Fn(windows::core::Error) -> ShareError + '_ {
    move |e| ShareError::Windows(format!("{what}: {e}"))
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().collect()
}

/// Puts `paths` on the clipboard as files, to be copied when pasted. The
/// clipboard belongs to `owner`, the app's window, while it holds them.
pub fn copy_files(owner: isize, paths: &[PathBuf]) -> Result<(), ShareError> {
    let list = drop_files(&paths.iter().map(|p| wide(p)).collect::<Vec<_>>());
    // Another program may hold the clipboard for a moment.
    open_clipboard(owner)?;
    let result = (|| {
        // SAFETY: the clipboard is open and ours.
        unsafe { EmptyClipboard() }.map_err(failed("empty the clipboard"))?;
        set(CF_HDROP.0.into(), &list)?;
        // SAFETY: a static, terminated format name.
        let effect = unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) };
        if effect != 0 {
            set(effect, &DROPEFFECT_COPY.to_le_bytes())?;
        }
        Ok(())
    })();
    // SAFETY: closes the clipboard this function opened.
    let _ = unsafe { CloseClipboard() };
    result
}

/// Drags `paths` with the pointer from `owner`, this thread's window, until the main
/// button comes up or Escape cancels. Only copying is offered: whatever takes them
/// leaves the originals as they are.
pub fn drag_files(owner: isize, paths: &[PathBuf]) -> Result<(), ShareError> {
    // SAFETY: counted per thread, and given back below once it succeeded.
    unsafe { OleInitialize(None) }.map_err(failed("start a drag"))?;
    let dragged = data_object(paths).and_then(|data| {
        let owner = HWND(owner as *mut _);
        // SAFETY: the window and the data live through the call, which returns once
        // the drag is over. What the drop says it did is not acted on.
        unsafe { SHDoDragDrop(Some(owner), &data, None, ole::DROPEFFECT_COPY) }
            .map(|_| ())
            .map_err(failed("drag"))
    });
    // SAFETY: pairs with the call above; the data object is gone.
    unsafe { OleUninitialize() };
    dragged
}

/// `paths` as Explorer hands files over: their list, for any program that takes files.
/// The thread has COM.
fn data_object(paths: &[PathBuf]) -> Result<IDataObject, ShareError> {
    let ids: Vec<*const ITEMIDLIST> = (paths.iter())
        // SAFETY: the path is terminated and lives through the call.
        .map(|p| unsafe { ILCreateFromPathW(&HSTRING::from(p.as_path())) }.cast_const())
        .collect();
    let data = if ids.iter().any(|id| id.is_null()) {
        Err(ShareError::Windows("a file to drag is gone".into()))
    } else {
        // SAFETY: every id is a live list, freed below; the array keeps its own.
        unsafe { SHCreateShellItemArrayFromIDLists(&ids) }
            // SAFETY: a live array, asked for the data object it can make.
            .and_then(|files| unsafe { files.BindToHandler(None, &BHID_DataObject) })
            .map_err(failed("gather the files"))
    };
    for id in ids {
        // SAFETY: made above and not used again; null is allowed.
        unsafe { ILFree(Some(id)) };
    }
    data
}

/// Opens the clipboard for `owner`, waiting a moment if another program holds it.
fn open_clipboard(owner: isize) -> Result<(), ShareError> {
    for _ in 0..10 {
        // SAFETY: `owner` is the app's live window (or 0); every caller closes the
        // clipboard once it opened.
        if unsafe { OpenClipboard(Some(HWND(owner as *mut _))) }.is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(ShareError::Windows("the clipboard is busy".into()))
}

/// The clipboard's text, if it holds any (a webhook address is pasted). The
/// clipboard is only read. The text may be a secret: callers must not log it.
pub fn read_text(owner: isize) -> Result<Option<String>, ShareError> {
    open_clipboard(owner)?;
    // SAFETY: the clipboard is open; the handle it gives stays the clipboard's and is
    // only locked, read within its size up to the first NUL, and unlocked before the
    // clipboard is closed.
    let text = unsafe {
        match GetClipboardData(CF_UNICODETEXT.0.into()) {
            Ok(handle) if !handle.is_invalid() => {
                let block = windows::Win32::Foundation::HGLOBAL(handle.0);
                let at = GlobalLock(block).cast::<u16>();
                if at.is_null() {
                    None
                } else {
                    let units = GlobalSize(block) / 2;
                    let all = std::slice::from_raw_parts(at, units);
                    let end = all.iter().position(|u| *u == 0).unwrap_or(units);
                    let text = String::from_utf16_lossy(&all[..end]);
                    let _ = GlobalUnlock(block);
                    Some(text)
                }
            }
            _ => None,
        }
    };
    // SAFETY: closes the clipboard this function opened.
    let _ = unsafe { CloseClipboard() };
    Ok(text)
}

/// Hands the clipboard (open, and ours) a copy of `bytes` as `format`.
fn set(format: u32, bytes: &[u8]) -> Result<(), ShareError> {
    // SAFETY: a moveable block of exactly `bytes.len()` bytes is allocated, locked,
    // filled within its size and unlocked. Once SetClipboardData takes it, the
    // system owns it; if that fails it is still ours and freed here.
    unsafe {
        let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(failed("allocate"))?;
        let at = GlobalLock(block).cast::<u8>();
        if at.is_null() {
            let _ = GlobalFree(Some(block));
            return Err(ShareError::Windows("lock the clipboard block".into()));
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), at, bytes.len());
        let _ = GlobalUnlock(block);
        if let Err(e) = SetClipboardData(format, Some(HANDLE(block.0))) {
            let _ = GlobalFree(Some(block));
            return Err(failed("set the clipboard")(e));
        }
    }
    Ok(())
}

/// Opens the file's folder in Explorer with the file selected. Runs on a
/// thread of its own, which COM needs set up its own way.
pub fn reveal(path: &Path) -> Result<(), ShareError> {
    let path = HSTRING::from(path.as_os_str());
    std::thread::spawn(move || {
        // SAFETY: COM is set up for this thread only and torn down before it ends;
        // the item list is made from a terminated path and freed once.
        unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let item = ILCreateFromPathW(&path);
            let result = if item.is_null() {
                Err(ShareError::Windows("no such file".into()))
            } else {
                let shown = SHOpenFolderAndSelectItems(item, None, 0).map_err(failed("reveal"));
                ILFree(Some(item));
                shown
            };
            if com {
                CoUninitialize();
            }
            result
        }
    })
    .join()
    .map_err(|_| ShareError::Windows("reveal".into()))?
}

/// The secret stored under `target` in Credential Manager, if any.
pub fn read_secret(target: &str) -> Result<Option<String>, ShareError> {
    let name = HSTRING::from(target);
    let mut found: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: `found` receives a block Windows allocated, read within its stated
    // blob size and freed once with CredFree.
    unsafe {
        match CredReadW(&name, CRED_TYPE_GENERIC, None, &mut found) {
            Ok(()) => {
                let c = &*found;
                // An empty one has no address.
                let blob = if c.CredentialBlob.is_null() {
                    &[]
                } else {
                    std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize)
                };
                let secret = String::from_utf8_lossy(blob).into_owned();
                CredFree(found.cast());
                Ok(Some(secret))
            }
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(None),
            Err(e) => Err(failed("read the credential")(e)),
        }
    }
}

/// Stores `secret` under `target` in Credential Manager, for this Windows user.
pub fn write_secret(target: &str, secret: &str) -> Result<(), ShareError> {
    let mut name: Vec<u16> = target.encode_utf16().chain([0]).collect();
    let mut user: Vec<u16> = "Glint".encode_utf16().chain([0]).collect();
    let mut blob = secret.as_bytes().to_vec();
    let credential = CREDENTIALW {
        Flags: CRED_FLAGS(0),
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(name.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR(user.as_mut_ptr()),
        ..Default::default()
    };
    // SAFETY: every pointer in `credential` points into a buffer alive for the call.
    unsafe { CredWriteW(&credential, 0) }.map_err(failed("store the credential"))
}

/// Removes the secret under `target`; none there is fine.
pub fn delete_secret(target: &str) -> Result<(), ShareError> {
    let name = HSTRING::from(target);
    // SAFETY: a terminated name.
    match unsafe { CredDeleteW(&name, CRED_TYPE_GENERIC, None) } {
        Ok(()) => Ok(()),
        Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
        Err(e) => Err(failed("remove the credential")(e)),
    }
}

/// An open WinHTTP handle, closed when dropped.
struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: a handle WinHTTP gave, closed once.
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn handle(h: *mut core::ffi::c_void, what: &str) -> Result<Handle, ShareError> {
    if h.is_null() {
        Err(failed(what)(windows::core::Error::from_thread()))
    } else {
        Ok(Handle(h))
    }
}

/// How a request travels.
#[derive(Clone, Copy)]
enum Way {
    /// Over TLS, through the proxy Windows names if there is one.
    Tls,
    /// Plain and straight, to a server of a test's own on this PC.
    #[cfg(test)]
    Loopback,
}

/// How much of a body is handed over at once. WinHTTP's timeout covers what it is handed
/// as a whole, whether its bytes move or not: this much goes out in time on any line that
/// moves at all, and is enough at once to fill a fast one.
const PIECE: usize = 64 * 1024;

/// One HTTPS request: `verb` to `url` with `headers` (CRLF-separated) and `body`.
/// Answers the status and the body. The user agent names Glint and nothing else.
///
/// It is given up on once nothing has moved for `still`, however long it takes in all.
pub fn request(
    verb: &str,
    url: &Url,
    headers: &str,
    body: &[u8],
    still: Duration,
) -> Result<(u16, Vec<u8>), ShareError> {
    exchange(Way::Tls, verb, url, headers, body, still, &mut |_, _| true)
}

/// The file at `url`, of `most` bytes at most. `told` hears how many have come, and of
/// how many where the server says; once it answers no, the rest is left.
pub fn download(
    url: &Url,
    most: usize,
    still: Duration,
    told: &mut Told<'_>,
) -> Result<Vec<u8>, ShareError> {
    fetch(Way::Tls, url, most, still, told)
}

fn fetch(
    way: Way,
    url: &Url,
    most: usize,
    still: Duration,
    told: &mut Told<'_>,
) -> Result<Vec<u8>, ShareError> {
    let mut all = None;
    let mut told = |got: usize, of: Option<usize>| {
        all = of;
        got.max(of.unwrap_or(0)) <= most && told(got, of)
    };
    match exchange(way, "GET", url, "", &[], still, &mut told)? {
        (200, body) if all.is_none_or(|all| all == body.len()) => Ok(body),
        (200, _) => Err(ShareError::Windows("read: cut short".into())),
        (status, _) => Err(ShareError::Status(status)),
    }
}

/// Hears how much of an answer has come, of how much if that is known, and says whether
/// to go on.
pub type Told<'a> = dyn FnMut(usize, Option<usize>) -> bool + 'a;

/// The number in the header `which` of the answer to `request`.
///
/// # Safety
/// `request` is a live request that was answered.
unsafe fn number(request: &Handle, which: u32) -> windows::core::Result<u32> {
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: the caller's request; the number is written into four bytes of its own.
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            which | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut value).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
    }?;
    Ok(value)
}

fn exchange(
    way: Way,
    verb: &str,
    url: &Url,
    headers: &str,
    body: &[u8],
    still: Duration,
    told: &mut Told<'_>,
) -> Result<(u16, Vec<u8>), ShareError> {
    let (access, flags) = match way {
        Way::Tls => (WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE),
        #[cfg(test)]
        Way::Loopback => (
            windows::Win32::Networking::WinHttp::WINHTTP_ACCESS_TYPE_NO_PROXY,
            windows::Win32::Networking::WinHttp::WINHTTP_OPEN_REQUEST_FLAGS(0),
        ),
    };
    let agent = HSTRING::from(format!("Glint/{}", env!("CARGO_PKG_VERSION")));
    let ms = i32::try_from(still.as_millis()).unwrap_or(i32::MAX);
    // SAFETY: each handle comes from the one before it and is closed (in reverse
    // order) when dropped; every string is terminated and outlives its call; the
    // body and read buffer are valid for their stated lengths.
    unsafe {
        let session = handle(
            WinHttpOpen(&agent, access, PCWSTR::null(), PCWSTR::null(), 0),
            "open",
        )?;
        WinHttpSetTimeouts(session.0, ms, ms, ms, ms).map_err(failed("timeouts"))?;
        let host = HSTRING::from(url.host.as_str());
        let connect = handle(WinHttpConnect(session.0, &host, url.port, 0), "connect")?;
        let verb = HSTRING::from(verb);
        let path = HSTRING::from(url.path.as_str());
        let request = handle(
            WinHttpOpenRequest(
                connect.0,
                &verb,
                &path,
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            ),
            "request",
        )?;
        let headers: Vec<u16> = headers.encode_utf16().collect();
        let length =
            u32::try_from(body.len()).map_err(|_| ShareError::Windows("too big".into()))?;
        WinHttpSendRequest(
            request.0,
            (!headers.is_empty()).then_some(&headers[..]),
            None,
            0,
            length,
            0,
        )
        .map_err(failed("send"))?;
        for piece in body.chunks(PIECE) {
            let mut taken = 0u32;
            WinHttpWriteData(
                request.0,
                Some(piece.as_ptr().cast()),
                piece.len() as u32,
                &mut taken,
            )
            .map_err(failed("send"))?;
            if taken as usize != piece.len() {
                return Err(ShareError::Windows("send: cut short".into()));
            }
        }
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(failed("receive"))?;
        let status = number(&request, WINHTTP_QUERY_STATUS_CODE).map_err(failed("status"))?;
        // Not every answer says how long it is.
        let all = number(&request, WINHTTP_QUERY_CONTENT_LENGTH).ok();
        let all = all.map(|n| n as usize);
        let mut out = Vec::new();
        loop {
            if !told(out.len(), all) {
                return Err(ShareError::Windows("read: left".into()));
            }
            let mut available = 0u32;
            WinHttpQueryDataAvailable(request.0, &mut available).map_err(failed("read"))?;
            if available == 0 {
                break;
            }
            let at = out.len();
            out.resize(at + available as usize, 0);
            let mut read = 0u32;
            WinHttpReadData(
                request.0,
                out[at..].as_mut_ptr().cast(),
                available,
                &mut read,
            )
            .map_err(failed("read"))?;
            out.truncate(at + read as usize);
            if read == 0 {
                break;
            }
        }
        drop(request);
        drop(connect);
        drop(session);
        Ok((status as u16, out))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    use super::*;

    /// A server on this PC that hands each request to `serve`, after its headers, and
    /// the address to reach it at.
    fn server(serve: impl FnOnce(std::net::TcpStream) + Send + 'static) -> Url {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bound");
        let port = listener.local_addr().expect("address").port();
        std::thread::spawn(move || {
            let (mut line, _) = listener.accept().expect("called");
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                line.read_exact(&mut byte).expect("headers");
                head.push(byte[0]);
            }
            serve(line);
        });
        Url {
            host: "127.0.0.1".into(),
            port,
            path: "/hooks/secret".into(),
        }
    }

    /// Files of two folders go as one list, by their own paths. The drag itself needs a
    /// hand.
    #[test]
    fn what_is_dragged_lists_the_files() {
        use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
        use windows::Win32::System::Ole::ReleaseStgMedium;
        use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
        let dir = tempfile::tempdir().expect("dir");
        let files = ["one", "tw\u{f6}"].map(|name| {
            let folder = dir.path().join(name);
            std::fs::create_dir(&folder).expect("folder");
            let file = folder.join(format!("{name} clip.mp4"));
            std::fs::write(&file, name).expect("file");
            file
        });
        // SAFETY: this test's thread; given back at its end.
        unsafe { OleInitialize(None) }.expect("OLE");
        let data = data_object(&files).expect("a data object");
        let format = FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        // SAFETY: the list is read into buffers of their own length, then released.
        let listed: Vec<PathBuf> = unsafe {
            let mut medium = data.GetData(&format).expect("a list of files");
            let drop = HDROP(medium.u.hGlobal.0);
            let count = DragQueryFileW(drop, u32::MAX, None);
            let path = |i| {
                let mut name = [0; 1024];
                let len = DragQueryFileW(drop, i, Some(&mut name)) as usize;
                PathBuf::from(String::from_utf16_lossy(&name[..len]))
            };
            let paths = (0..count).map(path).collect();
            ReleaseStgMedium(&mut medium);
            paths
        };
        assert_eq!(listed.len(), files.len());
        for (listed, file) in listed.iter().zip(&files) {
            // Windows may say a folder's short name another way.
            let whole = |p: &Path| p.canonicalize().expect("there");
            assert_eq!(whole(listed), whole(file));
        }
        let gone = [files[0].clone(), dir.path().join("gone.mp4")];
        assert!(data_object(&gone).is_err());
        drop(data);
        // SAFETY: pairs with the call above.
        unsafe { OleUninitialize() };
    }

    /// Bytes that say where they belong.
    fn body(bytes: usize) -> Vec<u8> {
        (0..bytes).map(|i| (i * 7 % 251) as u8).collect()
    }

    /// A line so slow that the whole takes many times the limit, though it moves all the
    /// time: the body arrives, whole.
    #[test]
    fn a_send_that_moves_is_not_given_up_on() {
        const LIMIT: Duration = Duration::from_secs(1);
        let sent = body(8_000_000);
        let length = sent.len();
        let (heard, taken) = std::sync::mpsc::channel();
        let url = server(move |mut line| {
            let mut got = Vec::new();
            let mut piece = vec![0; 50_000];
            while got.len() < length {
                let n = line.read(&mut piece).unwrap_or(0);
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&piece[..n]);
                std::thread::sleep(Duration::from_secs_f64(n as f64 / 1e6));
            }
            let _ = line.write_all(b"HTTP/1.1 204 No Content\r\n\r\n");
            let _ = heard.send(got);
        });
        let started = Instant::now();
        let answer = exchange(
            Way::Loopback,
            "POST",
            &url,
            "",
            &sent,
            LIMIT,
            &mut |_, _| true,
        );
        let took = started.elapsed();
        assert_eq!(answer.expect("sent").0, 204);
        assert!(took > 6 * LIMIT, "{took:?}");
        assert!(taken.recv().expect("ended") == sent);
    }

    /// A file comes whole and is told of as it does; one too big, cut short, missing or
    /// no longer wanted does not come at all.
    #[test]
    fn a_file_comes_whole_or_not_at_all() {
        const STILL: Duration = Duration::from_secs(5);
        let file = body(3_000_000);
        let get = |head: &str, sent: usize, most, mut told: Box<Told<'_>>| {
            let (head, sent) = (format!("HTTP/1.1 {head}\r\n\r\n"), file[..sent].to_vec());
            let url = server(move |mut line| {
                let _ = line.write_all(head.as_bytes());
                let _ = line.write_all(&sent);
            });
            fetch(Way::Loopback, &url, most, STILL, &mut told)
        };
        let whole = "200 OK\r\nContent-Length: 3000000";
        let mut heard = Vec::new();
        let told = Box::new(|got, of| {
            heard.push((got, of));
            true
        });
        assert!(get(whole, 3_000_000, 3_000_000, told).expect("whole") == file);
        assert_eq!(heard.first(), Some(&(0, Some(3_000_000))));
        assert_eq!(heard.last(), Some(&(3_000_000, Some(3_000_000))));
        assert!(heard.is_sorted() && heard.len() > 2);
        let on = || Box::new(|_, _| true);
        for (head, sent, most) in [
            (whole, 3_000_000, 2_999_999),
            ("200 OK\r\nConnection: close", 3_000_000, 1_000_000),
            (whole, 1_000_000, 3_000_000),
            ("404 Not Found\r\nContent-Length: 9", 9, 3_000_000),
        ] {
            assert!(get(head, sent, most, on()).is_err(), "{head}, {sent}");
        }
        let until = Box::new(|got, _| got < 1_000_000);
        assert!(get(whole, 3_000_000, 3_000_000, until).is_err());
    }

    /// A server that stops taking the body, and one that takes it all and never answers,
    /// are given up on while they still hold the line.
    #[test]
    fn a_send_that_stands_still_is_given_up_on() {
        const LIMIT: Duration = Duration::from_secs(1);
        const HOLDS: Duration = Duration::from_secs(60);
        let sent = body(5_000_000);
        for (bytes, takes) in [(5_000_000, 1_000_000), (100_000, 100_000)] {
            let url = server(move |mut line| {
                let _ = line.read_exact(&mut vec![0; takes]);
                std::thread::sleep(HOLDS);
            });
            let started = Instant::now();
            let answer = exchange(
                Way::Loopback,
                "POST",
                &url,
                "",
                &sent[..bytes],
                LIMIT,
                &mut |_, _| true,
            );
            let took = started.elapsed();
            let error = answer.expect_err("given up on").to_string();
            assert!(!error.contains("secret"), "the address is in the error");
            assert!((LIMIT..HOLDS / 2).contains(&took), "{bytes}: {took:?}");
        }
    }

    /// Held by a test that changes the Credential Manager: of two changes made at one
    /// moment, Windows can lose one.
    static STORE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Writes, reads and removes a throwaway entry in this user's Credential
    /// Manager.
    #[test]
    fn a_secret_round_trips_through_credential_manager() {
        let _turn = STORE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let target = "Glint/self-test";
        let secret = "https://discord.com/api/webhooks/1/t\u{e9}st";
        write_secret(target, secret).expect("write");
        assert_eq!(read_secret(target).expect("read").as_deref(), Some(secret));
        delete_secret(target).expect("delete");
        assert_eq!(read_secret(target).expect("read"), None);
        delete_secret(target).expect("deleting nothing is fine");
    }

    /// One emptied by hand in Windows' own Credential Manager holds nothing, not even a
    /// place where it would be.
    #[test]
    fn an_empty_secret_reads_as_one() {
        let _turn = STORE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let target = "Glint/self-test empty";
        write_secret(target, "").expect("write");
        let read = read_secret(target);
        delete_secret(target).expect("delete");
        assert_eq!(read.expect("read").as_deref(), Some(""));
    }
}
