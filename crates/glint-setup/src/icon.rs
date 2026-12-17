//! Glint's icon file (`glint.ico`): the app icon at the sizes Windows asks for, each
//! stored as PNG (read by Windows since Vista). The Start menu shortcut and Settings >
//! Apps show it.

use glint_core::tokens::Tokens;

/// The sizes, in pixels: small icons at 100-200% scale, then the large ones.
pub const SIZES: [u32; 7] = [16, 20, 24, 32, 40, 48, 256];

/// An icon file holding `images` (side in pixels, PNG bytes), in that order.
pub fn ico(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let header = 6 + 16 * images.len();
    let mut out = Vec::with_capacity(header + images.iter().map(|(_, b)| b.len()).sum::<usize>());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = header;
    for (side, bytes) in images {
        // 256 is written as 0: the field is a byte.
        let edge = if *side >= 256 { 0 } else { *side as u8 };
        out.extend_from_slice(&[edge, edge, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += bytes.len();
    }
    for (_, bytes) in images {
        out.extend_from_slice(bytes);
    }
    out
}

/// `glint.ico`, drawn from the built-in tokens.
pub fn glint_ico() -> Vec<u8> {
    let tokens = Tokens::builtin();
    let images: Vec<(u32, Vec<u8>)> = SIZES
        .iter()
        .filter_map(|&side| {
            let png = glint_ui::identity::app_icon(&tokens, side)?
                .encode_png()
                .ok()?;
            Some((side, png))
        })
        .collect();
    ico(&images)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_file_lists_every_size_and_points_at_its_png() {
        let file = glint_ico();
        let u16_at = |at: usize| u16::from_le_bytes([file[at], file[at + 1]]);
        let u32_at = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().expect("4"));
        assert_eq!(
            (u16_at(0), u16_at(2), u16_at(4)),
            (0, 1, SIZES.len() as u16)
        );
        let mut end = 6 + 16 * SIZES.len();
        for (i, side) in SIZES.iter().enumerate() {
            let entry = 6 + 16 * i;
            assert_eq!(u32::from(file[entry]), side % 256, "{side}");
            let (len, at) = (u32_at(entry + 8) as usize, u32_at(entry + 12) as usize);
            assert_eq!(at, end, "images follow one another");
            assert_eq!(&file[at + 1..at + 4], b"PNG");
            end = at + len;
        }
        assert_eq!(end, file.len());
    }
}
