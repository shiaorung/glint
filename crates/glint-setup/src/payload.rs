//! The files the setup carries, as one block of bytes: a magic, a count, then each
//! file's name, length, CRC-32 and bytes. The block is compressed on Windows (LZMS);
//! this layout is what is inside.

use thiserror::Error;

/// The first bytes of a payload.
pub const MAGIC: &[u8; 8] = b"GLNTPAY1";

/// A file to install.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// Its plain name, like `glint-app.exe`.
    pub name: String,
    /// Its contents.
    pub bytes: Vec<u8>,
}

/// Why a payload cannot be used.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PayloadError {
    /// It is empty: the setup was built without Glint inside.
    #[error("this setup carries nothing to install")]
    Empty,
    /// It is not a payload, or it is cut short.
    #[error("the payload is damaged")]
    Damaged,
    /// A file's bytes do not match their check.
    #[error("{0} is damaged")]
    Corrupt(String),
    /// A name that could reach outside the install folder.
    #[error("{0} is not a plain file name")]
    BadName(String),
}

/// Whether `name` is a plain file name (no folders, no `..`, nothing Windows refuses).
pub fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name != "."
        && name != ".."
        && !name.ends_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The CRC-32 (IEEE) of `bytes`.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for b in bytes {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// `files` as one block.
pub fn pack(files: &[File]) -> Vec<u8> {
    let mut out = Vec::with_capacity(files.iter().map(|f| f.bytes.len() + 64).sum());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(files.len() as u32).to_le_bytes());
    for f in files {
        out.extend_from_slice(&(f.name.len() as u16).to_le_bytes());
        out.extend_from_slice(f.name.as_bytes());
        out.extend_from_slice(&(f.bytes.len() as u64).to_le_bytes());
        out.extend_from_slice(&crc32(&f.bytes).to_le_bytes());
        out.extend_from_slice(&f.bytes);
    }
    out
}

/// The files in a block, each checked against its CRC and its name checked plain.
pub fn unpack(block: &[u8]) -> Result<Vec<File>, PayloadError> {
    if block.is_empty() {
        return Err(PayloadError::Empty);
    }
    let mut at = 0usize;
    let mut take = |n: usize| -> Result<&[u8], PayloadError> {
        let end = at.checked_add(n).ok_or(PayloadError::Damaged)?;
        let part = block.get(at..end).ok_or(PayloadError::Damaged)?;
        at = end;
        Ok(part)
    };
    if take(MAGIC.len())? != MAGIC {
        return Err(PayloadError::Damaged);
    }
    let le = |b: &[u8]| b.iter().rev().fold(0u64, |v, x| (v << 8) | u64::from(*x));
    let count = le(take(4)?);
    let mut files = Vec::new();
    for _ in 0..count {
        let name_len = le(take(2)?) as usize;
        let name =
            String::from_utf8(take(name_len)?.to_vec()).map_err(|_| PayloadError::Damaged)?;
        if !plain_name(&name) {
            return Err(PayloadError::BadName(name));
        }
        let size = usize::try_from(le(take(8)?)).map_err(|_| PayloadError::Damaged)?;
        let crc = le(take(4)?) as u32;
        let bytes = take(size)?.to_vec();
        if crc32(&bytes) != crc {
            return Err(PayloadError::Corrupt(name));
        }
        files.push(File { name, bytes });
    }
    if at != block.len() {
        return Err(PayloadError::Damaged);
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> Vec<File> {
        vec![
            File {
                name: "glint-app.exe".into(),
                bytes: b"MZ app".to_vec(),
            },
            File {
                name: "glint.exe".into(),
                bytes: Vec::new(),
            },
        ]
    }

    #[test]
    fn a_payload_comes_back_as_it_went_in() {
        assert_eq!(unpack(&pack(&files())), Ok(files()));
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926, "the standard check value");
    }

    #[test]
    fn a_damaged_or_hostile_payload_is_refused() {
        assert_eq!(unpack(&[]), Err(PayloadError::Empty));
        assert_eq!(unpack(b"NOTGLINT"), Err(PayloadError::Damaged));
        let mut block = pack(&files());
        let last = block.len() - 1;
        block.truncate(last);
        assert_eq!(unpack(&block), Err(PayloadError::Damaged));
        let mut block = pack(&files());
        // Flip a byte of the first file's contents.
        let at = MAGIC.len() + 4 + 2 + "glint-app.exe".len() + 8 + 4;
        block[at] ^= 1;
        assert_eq!(
            unpack(&block),
            Err(PayloadError::Corrupt("glint-app.exe".into()))
        );
        for name in ["..", "a/b.exe", r"..\evil.exe", "C:x.exe", "", "a.exe."] {
            let block = pack(&[File {
                name: name.into(),
                bytes: Vec::new(),
            }]);
            assert!(
                matches!(unpack(&block), Err(PayloadError::BadName(_))),
                "{name}"
            );
        }
    }
}
