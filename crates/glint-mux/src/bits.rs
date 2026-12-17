//! Bit-level reading and writing for codec headers: fixed-width fields, Exp-Golomb
//! codes (H.264, HEVC) and LEB128 (AV1).

/// Ran out of bits, or a code was longer than any valid one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("bitstream ended early or is malformed")]
pub struct BitsError;

/// Reads bits most-significant first.
#[derive(Clone, Debug)]
pub struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BitReader<'a> {
    /// Starts at the first bit of `data`.
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    /// Bits consumed so far.
    pub fn position(&self) -> usize {
        self.pos
    }

    /// One bit.
    pub fn bit(&mut self) -> Result<bool, BitsError> {
        let byte = *self.data.get(self.pos / 8).ok_or(BitsError)?;
        let bit = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Ok(bit == 1)
    }

    /// `n` bits (up to 64) as an unsigned number.
    pub fn bits(&mut self, n: u32) -> Result<u64, BitsError> {
        if n > 64 {
            return Err(BitsError);
        }
        let mut value = 0u64;
        for _ in 0..n {
            value = (value << 1) | u64::from(self.bit()?);
        }
        Ok(value)
    }

    /// `n` bits (up to 32).
    pub fn u32(&mut self, n: u32) -> Result<u32, BitsError> {
        if n > 32 {
            return Err(BitsError);
        }
        self.bits(n).map(|v| v as u32)
    }

    /// Skips `n` bits.
    pub fn skip(&mut self, n: usize) -> Result<(), BitsError> {
        if self.pos + n > self.data.len() * 8 {
            return Err(BitsError);
        }
        self.pos += n;
        Ok(())
    }

    /// Unsigned Exp-Golomb, `ue(v)`.
    pub fn ue(&mut self) -> Result<u32, BitsError> {
        let mut zeros = 0;
        while !self.bit()? {
            zeros += 1;
            if zeros > 31 {
                return Err(BitsError);
            }
        }
        let rest = self.u32(zeros)?;
        Ok(((1u64 << zeros) - 1 + u64::from(rest)) as u32)
    }

    /// Signed Exp-Golomb, `se(v)`.
    pub fn se(&mut self) -> Result<i32, BitsError> {
        let k = self.ue()?;
        let magnitude = k.div_ceil(2) as i32;
        Ok(if k % 2 == 1 { magnitude } else { -magnitude })
    }

    /// AV1 `uvlc()`.
    pub fn uvlc(&mut self) -> Result<u32, BitsError> {
        let mut zeros = 0;
        while !self.bit()? {
            zeros += 1;
            if zeros >= 32 {
                return Ok(u32::MAX);
            }
        }
        let rest = self.u32(zeros)?;
        Ok(((1u64 << zeros) - 1 + u64::from(rest)) as u32)
    }
}

/// Writes bits most-significant first.
#[derive(Clone, Debug, Default)]
pub struct BitWriter {
    bytes: Vec<u8>,
    bits: u32,
}

impl BitWriter {
    /// An empty writer.
    pub fn new() -> Self {
        Self::default()
    }

    /// One bit.
    pub fn bit(&mut self, on: bool) {
        if self.bits.is_multiple_of(8) {
            self.bytes.push(0);
        }
        if on && let Some(last) = self.bytes.last_mut() {
            *last |= 1 << (7 - self.bits % 8);
        }
        self.bits += 1;
    }

    /// The low `n` bits of `value`.
    pub fn bits(&mut self, value: u64, n: u32) {
        for i in (0..n).rev() {
            self.bit((value >> i) & 1 == 1);
        }
    }

    /// Unsigned Exp-Golomb, `ue(v)`.
    pub fn ue(&mut self, value: u32) {
        let v = u64::from(value) + 1;
        let len = 64 - v.leading_zeros();
        self.bits(0, len - 1);
        self.bits(v, len);
    }

    /// Signed Exp-Golomb, `se(v)`.
    pub fn se(&mut self, value: i32) {
        let k = if value > 0 {
            (value as u32) * 2 - 1
        } else {
            value.unsigned_abs() * 2
        };
        self.ue(k);
    }

    /// Whether the next bit starts a byte.
    pub fn is_aligned(&self) -> bool {
        self.bits.is_multiple_of(8)
    }

    /// Zero bits up to the next byte boundary.
    pub fn align_zero(&mut self) {
        while !self.is_aligned() {
            self.bit(false);
        }
    }

    /// Whole bytes; the writer must be aligned.
    pub fn bytes(&mut self, data: &[u8]) {
        debug_assert!(self.is_aligned());
        self.bytes.extend_from_slice(data);
        self.bits += (data.len() * 8) as u32;
    }

    /// H.264/HEVC `rbsp_trailing_bits()`: a one, then zeros to the byte boundary.
    pub fn trailing_bits(&mut self) {
        self.bit(true);
        self.align_zero();
    }

    /// The bytes written; a partial last byte is zero-padded.
    pub fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

/// Reads an AV1 `leb128()` from `data`; returns the value and its length in bytes.
pub fn leb128(data: &[u8]) -> Result<(u64, usize), BitsError> {
    let mut value = 0u64;
    for (i, byte) in data.iter().take(8).enumerate() {
        value |= u64::from(byte & 0x7f) << (i * 7);
        if byte & 0x80 == 0 {
            return Ok((value, i + 1));
        }
    }
    Err(BitsError)
}

/// Appends `value` as AV1 `leb128()`.
pub fn write_leb128(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

#[cfg(test)]
mod tests {
    use super::{BitReader, BitWriter, leb128, write_leb128};

    #[test]
    fn exp_golomb_round_trips() {
        let mut w = BitWriter::new();
        for v in [0u32, 1, 2, 3, 7, 8, 255, 65_535] {
            w.ue(v);
        }
        for v in [0i32, 1, -1, 2, -2, 100, -100] {
            w.se(v);
        }
        w.trailing_bits();
        let bytes = w.finish();
        let mut r = BitReader::new(&bytes);
        for v in [0u32, 1, 2, 3, 7, 8, 255, 65_535] {
            assert_eq!(r.ue().unwrap(), v);
        }
        for v in [0i32, 1, -1, 2, -2, 100, -100] {
            assert_eq!(r.se().unwrap(), v);
        }
        assert!(r.bit().unwrap(), "trailing one bit");
    }

    #[test]
    fn known_codes() {
        // ue: 0 -> 1, 1 -> 010, 2 -> 011, 3 -> 00100.
        let mut w = BitWriter::new();
        w.ue(0);
        w.ue(1);
        w.ue(2);
        w.ue(3);
        assert_eq!(w.finish(), [0b1010_0110, 0b0100_0000]);
        assert!(BitReader::new(&[0]).ue().is_err(), "runs off the end");
    }

    #[test]
    fn leb128_round_trips() {
        for v in [0u64, 1, 127, 128, 300, 1 << 20, (1 << 35) + 5] {
            let mut out = Vec::new();
            write_leb128(&mut out, v);
            assert_eq!(leb128(&out).unwrap(), (v, out.len()));
        }
    }
}
