//! Which video encoder to open, and in what order. Pure: the
//! Windows shell opens each in turn until one does.

use glint_core::config::EncoderChoice;
use glint_core::ipc::EncoderOffer;
use glint_core::media::Codec;

/// The encoders to try, in order, each with the codec to ask it for.
///
/// - The one chosen comes first, in the codec asked if it makes it, else in its
///   own first (the software encoder makes H.264 only): the choice was the
///   person's.
/// - Then Glint's own order ([`EncoderChoice::ORDER`]) in the codec asked, then in
///   H.264: a clip in another codec beats no clip.
/// - What the machine lacks is left out. With no offers known (the lists could not
///   be read), every encoder is tried, the software one in H.264.
/// - x264 is never in Glint's order: it runs only when chosen.
pub fn order(
    choice: EncoderChoice,
    codec: Codec,
    offers: &[EncoderOffer],
) -> Vec<(EncoderChoice, Codec)> {
    let makes = |who: EncoderChoice| -> Vec<Codec> {
        if offers.is_empty() {
            return match who {
                EncoderChoice::Software | EncoderChoice::X264 => vec![Codec::H264],
                EncoderChoice::Auto
                | EncoderChoice::Amd
                | EncoderChoice::Nvidia
                | EncoderChoice::Intel => vec![Codec::H264, Codec::Hevc, Codec::Av1],
            };
        }
        offers
            .iter()
            .find(|o| o.choice == who)
            .map(|o| o.codecs.clone())
            .unwrap_or_default()
    };
    let mut out: Vec<(EncoderChoice, Codec)> = Vec::new();
    let mut add = |pair: (EncoderChoice, Codec)| {
        if !out.contains(&pair) {
            out.push(pair);
        }
    };
    if choice != EncoderChoice::Auto {
        let own = makes(choice);
        if own.contains(&codec) {
            add((choice, codec));
        } else if let Some(&first) = own.first() {
            add((choice, first));
        }
    }
    for wanted in [codec, Codec::H264] {
        for who in EncoderChoice::ORDER {
            if makes(who).contains(&wanted) {
                add((who, wanted));
            }
        }
    }
    out
}

/// The longest side a graphics card's H.264 encoder takes.
const H264_SIDE: u32 = 4096;

/// The size to ask `who` for in `codec`, for a clip of `size`: its own, but H.264 is
/// made no larger than [`H264_SIDE`] on a side, the whole picture scaled down and its
/// sides even. For a main display 5120 wide no graphics card's encoder would open, and
/// Windows' own would encode it all on the processor beside the game. x264, chosen by
/// hand, takes any size.
pub fn fit(who: EncoderChoice, codec: Codec, size: (u32, u32)) -> (u32, u32) {
    let longest = size.0.max(size.1);
    if codec != Codec::H264 || who == EncoderChoice::X264 || longest <= H264_SIDE {
        return size;
    }
    let scaled = |side: u32| {
        let side = u64::from(side) * u64::from(H264_SIDE) / u64::from(longest);
        (u32::try_from(side).unwrap_or(H264_SIDE) & !1).max(2)
    };
    (scaled(size.0), scaled(size.1))
}

#[cfg(test)]
mod tests {
    use super::{fit, order};
    use glint_core::config::EncoderChoice::{self, Amd, Auto, Intel, Nvidia, Software, X264};
    use glint_core::ipc::EncoderOffer;
    use glint_core::media::Codec::{self, Av1, H264, Hevc};

    fn offer(choice: EncoderChoice, codecs: &[Codec]) -> EncoderOffer {
        EncoderOffer {
            choice,
            codecs: codecs.to_vec(),
        }
    }

    #[test]
    fn the_choice_comes_first_then_glints_order_then_h264() {
        // A laptop: Quick Sync without AV1, NVENC with it, and the software encoder.
        let offers = [
            offer(Nvidia, &[H264, Hevc, Av1]),
            offer(Intel, &[H264, Hevc]),
            offer(Software, &[H264]),
        ];
        assert_eq!(
            order(Auto, Hevc, &offers),
            [
                (Nvidia, Hevc),
                (Intel, Hevc),
                (Nvidia, H264),
                (Intel, H264),
                (Software, H264)
            ]
        );
        // Chosen, it leads; AV1 falls to H.264 where it is not made.
        assert_eq!(
            order(Intel, Av1, &offers),
            [
                (Intel, H264),
                (Nvidia, Av1),
                (Nvidia, H264),
                (Software, H264)
            ]
        );
        // The software encoder, chosen with HEVC, still leads: in H.264.
        assert_eq!(order(Software, Hevc, &offers)[0], (Software, H264));
        // One the machine lacks is left out: Glint's order runs.
        assert_eq!(order(Amd, H264, &offers)[0], (Nvidia, H264));
    }

    /// A 32:9, a 5K or an 8K display: no H.264 encoder of a graphics card opens at
    /// their size, and H.264 is what Glint records in unless told otherwise.
    #[test]
    fn a_display_too_wide_for_h264_is_scaled_whole() {
        let fits = [
            ((5120, 1440), (4096, 1152)),
            ((5120, 2160), (4096, 1728)),
            ((5120, 2880), (4096, 2304)),
            ((7680, 2160), (4096, 1152)),
            ((7680, 4320), (4096, 2304)),
            ((1440, 5120), (1152, 4096)),
            ((3840, 2160), (3840, 2160)),
            ((4096, 2304), (4096, 2304)),
            ((5000, 1410), (4096, 1154)),
        ];
        for (display, wanted) in fits {
            for who in [Auto, Amd, Nvidia, Intel, Software] {
                assert_eq!(fit(who, H264, display), wanted, "{who:?} {display:?}");
            }
            for codec in [Hevc, Av1] {
                assert_eq!(fit(Nvidia, codec, display), display, "{codec:?}");
            }
            assert_eq!(fit(X264, H264, display), display);
        }
    }

    #[test]
    fn x264_runs_only_when_chosen_and_in_h264() {
        let offers = [offer(Amd, &[H264, Hevc]), offer(X264, &[H264])];
        assert_eq!(
            order(X264, Hevc, &offers),
            [(X264, H264), (Amd, Hevc), (Amd, H264)]
        );
        assert!(
            !order(Auto, H264, &offers)
                .iter()
                .any(|(who, _)| *who == X264)
        );
        // Chosen but not found: Glint's order.
        assert_eq!(order(X264, H264, &offers[..1]), [(Amd, H264)]);
        // Nothing known: tried, in H.264, first.
        assert_eq!(order(X264, Hevc, &[])[0], (X264, H264));
    }

    #[test]
    fn with_no_offers_known_every_encoder_is_tried() {
        assert_eq!(
            order(Auto, Hevc, &[]),
            [
                (Amd, Hevc),
                (Nvidia, Hevc),
                (Intel, Hevc),
                (Amd, H264),
                (Nvidia, H264),
                (Intel, H264),
                (Software, H264)
            ]
        );
    }
}
