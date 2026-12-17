//! What the `GPU Engine` counters say, pure: the platform reads every engine's
//! utilization by instance name, this picks out Glint's video encoders or
//! the 3D engines an app in front renders on.

/// The load on the busiest video encode engine `pid` uses, percent, from
/// `(instance name, utilization)` pairs as the counters name them
/// (`pid_1234_luid_..._engtype_VideoEncode`). `None` when no such engine is listed
/// for the process (a software encoder, or a system without the counters).
///
/// Engines are taken one at a time, not summed: a GPU with two encoders at 60%
/// each is not at 120%, and the busier one is the one about to fall behind.
/// Shared codec engines (`engtype_VideoCodec`) count, since some GPUs encode there.
pub fn video_encode_load(pid: u32, instances: &[(String, f64)]) -> Option<f32> {
    busiest(
        pid,
        instances,
        &["engtype_videoencode", "engtype_videocodec"],
    )
}

/// The load on the busiest 3D engine `pid` uses, percent, from the same pairs as
/// [`video_encode_load`]. `None` when no such engine is listed for the process.
/// Some drivers name the 3D engine `Graphics_1`; it counts as 3D.
pub fn render_load(pid: u32, instances: &[(String, f64)]) -> Option<f32> {
    busiest(pid, instances, &["engtype_3d", "engtype_graphics"])
}

/// The busiest of `pid`'s engines whose type is one of `kinds` (lowercase).
fn busiest(pid: u32, instances: &[(String, f64)], kinds: &[&str]) -> Option<f32> {
    let prefix = format!("pid_{pid}_");
    instances
        .iter()
        .filter(|(name, _)| {
            let lower = name.to_ascii_lowercase();
            lower.starts_with(&prefix) && kinds.iter().any(|k| lower.contains(k))
        })
        .map(|(_, value)| if value.is_finite() { *value } else { 0.0 })
        .fold(None, |best: Option<f64>, v| {
            Some(best.map_or(v, |b| b.max(v)))
        })
        .map(|v| v.clamp(0.0, 100.0) as f32)
}

#[cfg(test)]
mod tests {
    use super::{render_load, video_encode_load};

    fn engine(pid: u32, kind: &str, load: f64) -> (String, f64) {
        (
            format!("pid_{pid}_luid_0x00000000_0x0000D1A5_phys_0_eng_3_engtype_{kind}"),
            load,
        )
    }

    #[test]
    fn only_this_process_video_encoders_count_and_the_busiest_wins() {
        let counters = [
            engine(42, "3D", 90.0),
            engine(42, "VideoEncode", 23.5),
            engine(42, "VideoEncode", 41.0),
            engine(7, "VideoEncode", 99.0),
            engine(420, "VideoEncode", 88.0),
        ];
        assert_eq!(video_encode_load(42, &counters), Some(41.0));
    }

    #[test]
    fn a_shared_codec_engine_counts_and_nothing_listed_is_none() {
        assert_eq!(
            video_encode_load(5, &[engine(5, "VideoCodec", 12.0)]),
            Some(12.0)
        );
        assert_eq!(video_encode_load(5, &[engine(5, "3D", 12.0)]), None);
        assert_eq!(
            video_encode_load(5, &[engine(5, "VideoEncode", 250.0)]),
            Some(100.0)
        );
    }

    #[test]
    fn an_apps_render_load_is_its_busiest_3d_engine() {
        let counters = [
            engine(42, "3D", 35.0),
            engine(42, "Graphics_1", 61.0),
            engine(42, "VideoDecode", 90.0),
            engine(42, "Copy", 95.0),
            engine(7, "3D", 99.0),
        ];
        assert_eq!(render_load(42, &counters), Some(61.0));
        assert_eq!(render_load(9, &counters), None);
        assert_eq!(
            render_load(5, &[engine(5, "VideoDecode", 80.0)]),
            None,
            "a player decoding video is not rendering"
        );
    }
}
