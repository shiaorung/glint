//! The optional Discord webhook: off until an address is pasted,
//! which is kept in Windows Credential Manager, never in a file.

use std::io::{self, Read};

use crate::http::{Url, parse_https};

/// The Credential Manager entry holding the webhook's address.
pub const CREDENTIAL: &str = "Glint/Discord webhook";

/// The address, if it is a Discord webhook's: the address itself is the secret, so
/// it is sent nowhere else.
pub fn discord(url: &str) -> Option<Url> {
    let url = parse_https(url)?;
    let hosts = [
        "discord.com",
        "discordapp.com",
        "ptb.discord.com",
        "canary.discord.com",
    ];
    if !hosts.contains(&url.host.as_str()) || url.port != 443 {
        return None;
    }
    let path = url.path.split('?').next().unwrap_or("");
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let ok = matches!(parts.as_slice(), ["api", "webhooks", id, token]
        if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) && !token.is_empty());
    ok.then_some(url)
}

/// A `multipart/form-data` body carrying one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    /// The `Content-Type` header's value, with the boundary.
    pub content_type: String,
    /// The body.
    pub body: Vec<u8>,
}

/// The body that posts `file`, `length` bytes long, as the message's one attachment,
/// named `file_name` (anything but letters, digits, `.`, `-` and `_` becomes `_`). The
/// file is read into the body itself: a share can be hundreds of megabytes.
pub fn form(file_name: &str, file: &mut impl Read, length: usize) -> io::Result<Form> {
    let name: String = file_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let head = |boundary: &str| {
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"files[0]\"; \
             filename=\"{name}\"\r\nContent-Type: video/mp4\r\n\r\n"
        )
    };
    // Any boundary holds the place: the one to use is as long, and is known once the
    // file is there to look through.
    let place = head(&boundary(&[]));
    let mut body = Vec::new();
    // Room for all of it at once, or an error: a file past the memory there is.
    body.try_reserve_exact(place.len() + length + 256)?;
    body.extend_from_slice(place.as_bytes());
    file.read_to_end(&mut body)?;
    let boundary = boundary(&body[place.len()..]);
    body[..place.len()].copy_from_slice(head(&boundary).as_bytes());
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    Ok(Form {
        content_type: format!("multipart/form-data; boundary={boundary}"),
        body,
    })
}

/// A boundary found nowhere in `bytes`, always 22 bytes long.
fn boundary(bytes: &[u8]) -> String {
    (0u64..)
        .map(|n| format!("glint-{:016x}", fnv(bytes.len() as u64 ^ n.rotate_left(17))))
        .find(|b| !bytes.windows(b.len()).any(|w| w == b.as_bytes()))
        .unwrap_or_else(|| "glint".into())
}

fn fnv(x: u64) -> u64 {
    x.to_le_bytes().iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Whether the webhook took it.
pub fn sent(status: u16) -> bool {
    (200..300).contains(&status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_discord_webhook_addresses_are_kept() {
        assert!(discord("https://discord.com/api/webhooks/123/tok-en_x").is_some());
        assert!(discord("https://canary.discord.com/api/webhooks/1/t?wait=true").is_some());
        for bad in [
            "https://discord.com/api/webhooks/abc/tok",
            "https://discord.com/api/webhooks/123",
            "https://discord.com/api/channels/1/messages",
            "https://evil.com/api/webhooks/1/t",
            "https://discord.com.evil.com/api/webhooks/1/t",
            "http://discord.com/api/webhooks/1/t",
            "https://discord.com:8443/api/webhooks/1/t",
        ] {
            assert!(discord(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_form_carries_the_file_whole_between_boundaries_found_nowhere_in_it() {
        let bytes: Vec<u8> = (0..5000u32).map(|i| (i * 7 % 251) as u8).collect();
        let f = form("2026-12-06 \"clip\".mp4", &mut &bytes[..], bytes.len()).unwrap();
        let boundary = f.content_type.split("boundary=").nth(1).unwrap();
        let text = String::from_utf8_lossy(&f.body);
        assert!(text.starts_with(&format!("--{boundary}\r\n")));
        assert!(text.contains("filename=\"2026-12-06__clip_.mp4\""));
        assert!(
            f.body
                .ends_with(format!("\r\n--{boundary}--\r\n").as_bytes())
        );
        let start = f.body.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        assert_eq!(&f.body[start..start + bytes.len()], &bytes[..]);
        assert_eq!(
            f.body
                .windows(boundary.len())
                .filter(|w| *w == boundary.as_bytes())
                .count(),
            2
        );
    }

    /// A file that notes where in memory each part of it was read to.
    struct Traced<'a>(&'a [u8], Vec<usize>);

    impl Read for Traced<'_> {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            let n = self.0.read(into)?;
            if n > 0 {
                self.1.push(into.as_ptr() as usize);
            }
            Ok(n)
        }
    }

    /// A share can be hundreds of megabytes: it is read into the body itself, never
    /// into a copy beside it, and the body grows no further than it must.
    #[test]
    fn a_big_file_is_held_once() {
        let bytes = vec![7u8; 5_000_000];
        let mut file = Traced(&bytes, Vec::new());
        let f = form("clip.mp4", &mut file, bytes.len()).unwrap();
        let body = f.body.as_ptr_range();
        let body = body.start as usize..body.end as usize;
        assert!(!file.1.is_empty());
        assert!(file.1.iter().all(|at| body.contains(at)));
        assert!(f.body.capacity() < bytes.len() + 4096);
        // A file that grew since it was measured still goes whole.
        let grown = form("clip.mp4", &mut &bytes[..], 10).unwrap();
        assert_eq!(grown, f);
    }

    #[test]
    fn a_boundary_avoids_the_bytes() {
        // 26 bytes holding the first boundary tried for 26 bytes.
        let first = format!("glint-{:016x}", fnv(26));
        let tricky = format!("xx{first}yy");
        assert_eq!(tricky.len(), 26);
        let chosen = boundary(tricky.as_bytes());
        assert_ne!(chosen, first);
        assert!(!tricky.contains(&chosen));
        let f = form("a.mp4", &mut tricky.as_bytes(), tricky.len()).unwrap();
        assert!(f.content_type.ends_with(&chosen), "{}", f.content_type);
        assert!(f.body.starts_with(format!("--{chosen}\r\n").as_bytes()));
        assert!(sent(204) && sent(200) && !sent(413) && !sent(401));
    }
}
