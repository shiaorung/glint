//! Property tests for the muxer's codec plumbing: bit-exact round trips
//! of the readers and writers, and parsers that never panic on what a file holds.
//! Seeds are fixed; nothing touches the disk.

use glint_core::media::{AudioCodec, AudioInfo};
use glint_mux::aac::{config_from_esds, sample_entry};
use glint_mux::bits::{BitReader, BitWriter, leb128, write_leb128};
use glint_mux::nal::split_annex_b;
use proptest::prelude::*;
use proptest::test_runner::{Config as ProptestConfig, RngSeed};

fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        rng_seed: RngSeed::Fixed(0x6C69_6E74),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

/// One field written to a bitstream.
#[derive(Clone, Debug)]
enum Field {
    Bits(u64, u32),
    Ue(u32),
    Se(i32),
}

fn field() -> impl Strategy<Value = Field> {
    prop_oneof![
        (any::<u64>(), 1u32..=64)
            .prop_map(|(v, n)| Field::Bits(if n == 64 { v } else { v & ((1 << n) - 1) }, n)),
        (0u32..u32::MAX).prop_map(Field::Ue),
        (-i32::MAX..i32::MAX).prop_map(Field::Se),
    ]
}

proptest! {
    #![proptest_config(config(1024))]

    /// Whatever fields are written, they read back exactly, in order.
    #[test]
    fn bit_fields_read_back_as_written(fields in prop::collection::vec(field(), 0..40)) {
        let mut w = BitWriter::new();
        for f in &fields {
            match *f {
                Field::Bits(v, n) => w.bits(v, n),
                Field::Ue(v) => w.ue(v),
                Field::Se(v) => w.se(v),
            }
        }
        w.align_zero();
        let data = w.finish();
        let mut r = BitReader::new(&data);
        for f in &fields {
            match *f {
                Field::Bits(v, n) => prop_assert_eq!(r.bits(n).ok(), Some(v)),
                Field::Ue(v) => prop_assert_eq!(r.ue().ok(), Some(v)),
                Field::Se(v) => prop_assert_eq!(r.se().ok(), Some(v)),
            }
        }
    }

    /// LEB128 (AV1's sizes) round-trips every value that fits AV1's eight bytes and
    /// says how long it was.
    ///
    /// Counterexample to "every u64": `write_leb128` writes 2^56 and up
    /// in nine or ten bytes, which `leb128` refuses, as AV1 allows at most eight
    /// (and values under 2^32). Glint only writes OBU sizes, far below either.
    #[test]
    fn leb128_round_trips(value in 0u64..1 << 56, tail in prop::collection::vec(any::<u8>(), 0..4)) {
        let mut out = Vec::new();
        write_leb128(&mut out, value);
        let n = out.len();
        out.extend(tail);
        prop_assert_eq!(leb128(&out).ok(), Some((value, n)));
    }

    /// Annex B framing: units without zero runs split back out exactly, behind 3-
    /// or 4-byte start codes.
    #[test]
    fn annex_b_units_split_back_out(
        units in prop::collection::vec(prop::collection::vec(1u8..=255, 1..64), 0..12),
        long in prop::collection::vec(any::<bool>(), 12),
    ) {
        let mut data = Vec::new();
        for (u, l) in units.iter().zip(long) {
            if l {
                data.push(0);
            }
            data.extend([0, 0, 1]);
            data.extend(u);
        }
        let split = split_annex_b(&data);
        prop_assert_eq!(split, units.iter().map(Vec::as_slice).collect::<Vec<_>>());
    }

    /// 6b9b468: every track sounds where the file has it, which starts with its
    /// configuration being found. The reader never panics on any `esds` bytes.
    #[test]
    fn an_esds_of_any_bytes_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..96)) {
        let _ = config_from_esds(&bytes);
    }
}

/// 6b9b468: what the writer puts in an `esds` the reader finds again, for every AAC
/// rate and channel count the format names and a spread of bitrates. Exhaustive
/// over 13 rates x 7 layouts x 4 bitrates (364 cases).
#[test]
fn every_aac_config_written_is_read_back() {
    let rates = [
        96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025,
        8_000, 7_350,
    ];
    for rate in rates {
        for channels in 1..=7 {
            for bitrate in [0, 96_000, 160_000, u32::MAX] {
                let info = AudioInfo {
                    codec: AudioCodec::Aac,
                    rate,
                    channels,
                    bitrate,
                };
                let entry =
                    sample_entry(&info).unwrap_or_else(|e| panic!("{rate} {channels}: {e}"));
                let asc = glint_mux::aac::audio_specific_config(rate, channels)
                    .unwrap_or_else(|e| panic!("{e}"));
                assert_eq!(
                    config_from_esds(&entry.config),
                    Some(asc.to_vec()),
                    "{rate} Hz, {channels} channels"
                );
            }
        }
    }
}
