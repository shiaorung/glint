//! The clipboard's file list: what Explorer puts there on Copy, so a paste
//! into Discord or a folder takes the file itself.

/// `sizeof(DROPFILES)`: the file list starts right after it.
const HEADER: u32 = 20;

/// The bytes of a `CF_HDROP` naming `paths` (each UTF-16, without a terminator): a
/// `DROPFILES` header saying the list is wide, then each path ending in a zero, then
/// one more zero.
pub fn drop_files(paths: &[Vec<u16>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&HEADER.to_le_bytes()); // pFiles
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.x
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.y
    out.extend_from_slice(&0i32.to_le_bytes()); // fNC
    out.extend_from_slice(&1i32.to_le_bytes()); // fWide
    for path in paths {
        for unit in path.iter().chain(&[0]) {
            out.extend_from_slice(&unit.to_le_bytes());
        }
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// `DROPEFFECT_COPY` for the "Preferred DropEffect" format: a paste copies the
/// file and never moves it out of the library.
pub const DROPEFFECT_COPY: u32 = 1;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_file_is_a_wide_list_ending_in_two_zeros() {
        let path: Vec<u16> = r"C:\v\a.mp4".encode_utf16().collect();
        let bytes = drop_files(std::slice::from_ref(&path));
        assert_eq!(bytes.len(), 20 + (path.len() + 2) * 2);
        assert_eq!(&bytes[..4], &20u32.to_le_bytes());
        assert_eq!(&bytes[16..20], &1i32.to_le_bytes(), "wide");
        let units: Vec<u16> = bytes[20..]
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(&units[..path.len()], &path[..]);
        assert_eq!(&units[path.len()..], &[0, 0]);
    }
}
