//! Which libraries a program needs before it can start, read from its file. One that
//! is missing stops it with Windows' own message, before any code of Glint's runs.

/// The libraries the program in `bytes` (a 64-bit one) needs to start, lowercase, but
/// those it loads only as it first calls them. `None` for a file that is no program.
pub fn at_start(bytes: &[u8]) -> Option<Vec<String>> {
    let pe = u32_at(bytes, 0x3c)? as usize;
    if bytes.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let sections = usize::from(u16_at(bytes, pe + 6)?);
    let optional = pe + 24;
    let table = optional + usize::from(u16_at(bytes, pe + 20)?);
    // Where in the file what is loaded at `address` lies.
    let place = |address: usize| {
        (0..sections).find_map(|i| {
            let at = table + 40 * i;
            let field = |offset: usize| u32_at(bytes, at + offset).map(|v| v as usize);
            let (loaded, size, file) = (field(12)?, field(16)?, field(20)?);
            let inside = (loaded..loaded + size).contains(&address);
            inside.then(|| address - loaded + file)
        })
    };
    let mut entry = place(u32_at(bytes, optional + 112 + 8)? as usize)?;
    let mut names = Vec::new();
    loop {
        let name = u32_at(bytes, entry + 12)? as usize;
        if name == 0 {
            return Some(names);
        }
        let name = bytes.get(place(name)?..)?;
        let name = &name[..name.iter().position(|b| *b == 0)?];
        names.push(String::from_utf8_lossy(name).to_ascii_lowercase());
        entry += 20;
    }
}

/// Whether some Windows that Glint runs on lacks `dll`: Visual C++'s runtime comes with
/// other programs only, and the media libraries are left out of the N editions.
pub fn is_missing_somewhere(dll: &str) -> bool {
    let missing = [
        "vcruntime",
        "msvcp",
        "concrt",
        "vcomp",
        "mf.dll",
        "mfplat.dll",
        "mfreadwrite.dll",
    ];
    missing.iter().any(|name| dll.starts_with(name))
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let two = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(two.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(four.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::{at_start, is_missing_somewhere};

    /// Read from this test's own program, which starts with Windows' core library.
    #[test]
    #[cfg(windows)]
    fn a_program_s_libraries_are_read_from_its_file() {
        let own = std::env::current_exe().expect("a path");
        let bytes = std::fs::read(own).expect("read");
        let needs = at_start(&bytes).expect("a program");
        assert!(needs.iter().any(|dll| dll == "kernel32.dll"), "{needs:?}");
        // Cut short anywhere, it is no program, and nothing breaks.
        for end in (0..4096).step_by(7) {
            assert_eq!(at_start(&bytes[..end]), None, "{end}");
        }
    }

    #[test]
    fn what_a_fresh_windows_lacks_is_known() {
        for dll in [
            "vcruntime140.dll",
            "vcruntime140_1.dll",
            "msvcp140.dll",
            "mfplat.dll",
        ] {
            assert!(is_missing_somewhere(dll), "{dll}");
        }
        for dll in [
            "kernel32.dll",
            "d3d11.dll",
            "mmdevapi.dll",
            "api-ms-win-crt-math-l1-1-0.dll",
        ] {
            assert!(!is_missing_somewhere(dll), "{dll}");
        }
    }
}
