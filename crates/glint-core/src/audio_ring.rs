//! The replay buffer's audio side: one ring of encoded packets per
//! track, each with its waveform peaks, and the cut that gives a clip exactly the
//! video's time range.
//!
//! Every packet holds [`AudioInfo::PACKET_FRAMES`] frames, and every packet decodes on
//! its own except for the overlap AAC carries from the packet before. So a cut starts
//! one packet early and says how many frames to skip (the file's edit list), and
//! holes (a track that started late, or a restart between sessions) are filled with
//! a packet of encoded silence, so the track always spans the whole clip.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use crate::audio::PEAK_FRAMES;
use crate::clock::Timestamp;
use crate::media::{AudioInfo, Packet};

/// One packet in a cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CutPacket {
    /// Encoded bytes.
    pub data: Arc<[u8]>,
    /// Frames this packet lasts in the file (1024, or a few more or less where two
    /// sessions meet).
    pub frames: u32,
    /// Encoded silence filling a hole.
    pub filler: bool,
}

/// A track's share of a clip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioCut {
    /// The stream.
    pub info: AudioInfo,
    /// Packets in order, gapless.
    pub packets: Vec<CutPacket>,
    /// Frames before the clip's start: the edit list skips them.
    pub skip: u32,
    /// Waveform peaks from the clip's start, one per [`PEAK_FRAMES`] frames.
    pub peaks: Vec<u16>,
}

impl AudioCut {
    /// Packets that are filler.
    pub fn fillers(&self) -> usize {
        self.packets.iter().filter(|p| p.filler).count()
    }

    /// Frames in all packets.
    pub fn frames(&self) -> u64 {
        self.packets.iter().map(|p| u64::from(p.frames)).sum()
    }

    /// This cut or one taken later of the same range: the later one when it is the
    /// same stream with less filler (the newest audio arrived meanwhile), else this
    /// one (the buffer started over or aged out meanwhile). Never worse than this.
    #[must_use]
    pub fn or_later(self, later: Option<AudioCut>) -> AudioCut {
        match later {
            Some(later) if later.info == self.info && later.fillers() < self.fillers() => later,
            _ => self,
        }
    }
}

#[derive(Clone, Debug)]
struct Held {
    packet: Packet,
    peaks: Arc<[u16]>,
}

/// A ring of audio packets with an age cap.
#[derive(Clone, Debug)]
pub struct AudioRing {
    info: Option<AudioInfo>,
    silence: Option<Arc<[u8]>>,
    max_age: Duration,
    held: VecDeque<Held>,
    bytes: usize,
}

impl AudioRing {
    /// An empty ring keeping `max_age` behind its newest packet.
    pub fn new(max_age: Duration) -> Self {
        Self {
            info: None,
            silence: None,
            max_age,
            held: VecDeque::new(),
            bytes: 0,
        }
    }

    /// Changes the age cap.
    pub fn set_max_age(&mut self, max_age: Duration) {
        self.max_age = max_age;
        self.evict();
    }

    /// The stream held, if any.
    pub fn info(&self) -> Option<AudioInfo> {
        self.info
    }

    /// Starts a session producing `info`; `silence` is one encoded packet of silence
    /// for it. A different stream cannot share a track, so the old packets go.
    /// Returns whether they did.
    pub fn begin(&mut self, info: AudioInfo, silence: Arc<[u8]>) -> bool {
        let cleared = self.info.is_some_and(|old| old != info) && !self.held.is_empty();
        if self.info != Some(info) {
            self.clear();
            self.info = Some(info);
        }
        self.silence = Some(silence);
        cleared
    }

    /// Drops every packet, and the room they took. The stream stays.
    pub fn clear(&mut self) {
        self.held = VecDeque::new();
        self.bytes = 0;
    }

    /// Appends a packet and its peaks. A packet not after the newest is dropped.
    pub fn push(&mut self, packet: Packet, peaks: Arc<[u16]>) -> bool {
        if self.info.is_none() {
            return false;
        }
        if self
            .held
            .back()
            .is_some_and(|h| packet.time <= h.packet.time)
        {
            return false;
        }
        self.bytes += packet.data.len();
        self.held.push_back(Held { packet, peaks });
        self.evict();
        true
    }

    fn evict(&mut self) {
        let Some(newest) = self.held.back().map(|h| h.packet.time) else {
            return;
        };
        while self
            .held
            .front()
            .is_some_and(|h| newest.saturating_since(h.packet.time) > self.max_age)
        {
            if let Some(old) = self.held.pop_front() {
                self.bytes -= old.packet.data.len();
            }
        }
    }

    /// Time from the first packet to the end of the last, and bytes held.
    pub fn stats(&self) -> (Duration, usize) {
        let span = match (self.held.front(), self.held.back(), self.info) {
            (Some(first), Some(last), Some(info)) => {
                (last.packet.time + info.packet_duration()).saturating_since(first.packet.time)
            }
            _ => Duration::ZERO,
        };
        (span, self.bytes)
    }

    /// Whether the newest packet lasts until `to`, so a cut ending there needs no
    /// silence at its end.
    pub fn reaches(&self, to: Timestamp) -> bool {
        match (self.held.back(), self.info) {
            (Some(last), Some(info)) => last.packet.time + info.packet_duration() >= to,
            _ => false,
        }
    }

    /// The track for a clip from `from` to `to`. `None` when the ring never held a
    /// packet; a ring with nothing in range gives silence.
    pub fn cut(&self, from: Timestamp, to: Timestamp) -> Option<AudioCut> {
        let info = self.info?;
        let first_held = self.held.front()?;
        let d = AudioInfo::PACKET_FRAMES;
        let packet_time = info.packet_duration();
        let prime_from = Timestamp::from_nanos(
            from.as_nanos()
                .saturating_sub(u64::try_from(packet_time.as_nanos()).unwrap_or(0)),
        );

        // The first packet sits on the grid of the nearest held packet, at or just
        // before `prime_from`: a real packet when one is there, else silence.
        let step = |n: u128| packet_time.as_nanos() * n;
        let start = if let Some(i) = self.held.iter().rposition(|h| h.packet.time <= prime_from) {
            let anchor = self.held[i].packet.time;
            let behind = prime_from.saturating_since(anchor).as_nanos();
            let steps = behind / packet_time.as_nanos().max(1);
            anchor + Duration::from_nanos(u64::try_from(step(steps)).unwrap_or(0))
        } else {
            let ahead = first_held.packet.time.saturating_since(prime_from);
            let steps = ahead.as_nanos().div_ceil(packet_time.as_nanos().max(1));
            let back = packet_time * u32::try_from(steps).unwrap_or(u32::MAX);
            Timestamp::from_nanos(
                first_held
                    .packet
                    .time
                    .as_nanos()
                    .saturating_sub(u64::try_from(back.as_nanos()).unwrap_or(0)),
            )
        };
        let rate = u128::from(info.rate);
        let pos = |t: Timestamp| -> i64 {
            let nanos = i128::from(t.as_nanos()) - i128::from(start.as_nanos());
            let frames = (nanos.unsigned_abs() * rate + 500_000_000) / 1_000_000_000;
            let frames = i64::try_from(frames).unwrap_or(i64::MAX);
            if nanos < 0 { -frames } else { frames }
        };
        let end = pos(to);
        let silence = self
            .silence
            .clone()
            .unwrap_or_else(|| Arc::from(Vec::new()));
        let silent_peaks = vec![0u16; d as usize / PEAK_FRAMES];

        let mut packets: Vec<CutPacket> = Vec::new();
        let mut peaks: Vec<u16> = Vec::new();
        let mut cursor = 0i64;
        let d64 = i64::from(d);
        let fill = |packets: &mut Vec<CutPacket>, peaks: &mut Vec<u16>, cursor: &mut i64| {
            packets.push(CutPacket {
                data: Arc::clone(&silence),
                frames: d,
                filler: true,
            });
            peaks.extend_from_slice(&silent_peaks);
            *cursor += d64;
        };
        for held in self
            .held
            .iter()
            .filter(|h| h.packet.time >= start && h.packet.time < to)
        {
            let at = pos(held.packet.time);
            while at - cursor >= d64 {
                fill(&mut packets, &mut peaks, &mut cursor);
            }
            // Where two sessions meet off the grid, the packet before absorbs the
            // remainder (under one packet), so every later time stays exact; with
            // none before it, as much silence leads.
            if at != cursor {
                if let Some(last) = packets.last_mut() {
                    let frames = i64::from(last.frames) + at - cursor;
                    last.frames = u32::try_from(frames.max(1)).unwrap_or(d);
                } else {
                    packets.push(CutPacket {
                        data: Arc::clone(&silence),
                        frames: u32::try_from(at - cursor).unwrap_or(d),
                        filler: true,
                    });
                }
            }
            packets.push(CutPacket {
                data: Arc::clone(&held.packet.data),
                frames: d,
                filler: false,
            });
            // Its peaks go where it plays: the packet before may have grown or
            // shrunk to meet it, and its peaks with it.
            peaks.resize(usize::try_from(at).unwrap_or(0) / PEAK_FRAMES, 0);
            peaks.extend_from_slice(&held.peaks);
            cursor = at + d64;
        }
        while cursor < end {
            fill(&mut packets, &mut peaks, &mut cursor);
        }
        let skip = u32::try_from(pos(from).max(0)).unwrap_or(0);
        let first_peak = skip as usize / PEAK_FRAMES;
        let wanted = usize::try_from(end.saturating_sub(i64::from(skip)).max(0))
            .unwrap_or(0)
            .div_ceil(PEAK_FRAMES);
        let peaks = peaks.into_iter().skip(first_peak).take(wanted).collect();
        Some(AudioCut {
            info,
            packets,
            skip,
            peaks,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::AudioRing;
    use crate::clock::Timestamp;
    use crate::media::{AudioCodec, AudioInfo, Packet};
    use std::sync::Arc;
    use std::time::Duration;

    const INFO: AudioInfo = AudioInfo {
        codec: AudioCodec::Pcm,
        rate: 48_000,
        channels: 2,
        bitrate: 0,
    };

    /// Packet `k` of a session starting at `origin` seconds.
    fn packet(origin: f64, k: u64) -> Packet {
        let nanos = (origin * 1e9) as u64 + k * 1024 * 1_000_000_000 / 48_000;
        Packet {
            time: Timestamp::from_nanos(nanos),
            keyframe: true,
            data: Arc::from(vec![1u8; 8]),
        }
    }

    fn ring_with(sessions: &[(f64, u64)]) -> AudioRing {
        let mut ring = AudioRing::new(Duration::from_secs(600));
        ring.begin(INFO, Arc::from(vec![0u8; 8]));
        for (origin, count) in sessions {
            for k in 0..*count {
                ring.push(packet(*origin, k), Arc::from(vec![1000u16; 4]));
            }
        }
        ring
    }

    fn secs(s: f64) -> Timestamp {
        Timestamp::from_nanos((s * 1e9).round() as u64)
    }

    #[test]
    fn a_cut_starts_one_packet_early_and_skips_to_the_exact_start() {
        // 10 s of audio from t = 100 s.
        let ring = ring_with(&[(100.0, 469)]);
        let cut = ring.cut(secs(103.0), secs(106.0)).unwrap();
        assert_eq!(cut.fillers(), 0);
        // The first packet starts at or before 103 s minus one packet.
        let skip_s = f64::from(cut.skip) / 48_000.0;
        assert!(
            (1024.0 / 48_000.0..2048.0 / 48_000.0).contains(&skip_s),
            "{skip_s}"
        );
        // Frame `skip` lands exactly on 103 s: packet k starts at 100 + k * 1024/48000.
        let first_k = ((103.0f64 - 100.0) * 48_000.0 / 1024.0 - 1.0).floor() as u64;
        let first = 100.0 + first_k as f64 * 1024.0 / 48_000.0;
        assert!((first + skip_s - 103.0).abs() < 1.0 / 48_000.0);
        // Enough packets to reach 106 s, and peaks for exactly 3 s.
        assert!(cut.frames() >= u64::from(cut.skip) + 3 * 48_000);
        assert_eq!(cut.peaks.len(), (3 * 48_000usize).div_ceil(256));
        assert!(cut.packets.iter().all(|p| p.frames == 1024));
    }

    #[test]
    fn a_track_that_started_late_is_led_by_silence() {
        // The mic joined at 104 s; the clip starts at 103 s.
        let ring = ring_with(&[(104.0, 100)]);
        let cut = ring.cut(secs(103.0), secs(105.0)).unwrap();
        let leading = cut.packets.iter().take_while(|p| p.filler).count();
        assert_eq!(leading, 48);
        assert!(
            cut.packets.iter().all(|p| p.frames == 1024),
            "on one grid, every packet lasts exactly what it holds"
        );
        // Real audio begins at exactly 104 s in the file's timeline.
        let before: u64 = cut.packets[..leading]
            .iter()
            .map(|p| u64::from(p.frames))
            .sum();
        let at = (before as f64 - f64::from(cut.skip)) / 48_000.0;
        assert!((at - 1.0).abs() < 1.0 / 48_000.0, "{at}");
        assert_eq!(cut.peaks[0], 0);
        assert_eq!(*cut.peaks.last().unwrap(), 1000);
    }

    /// A clip that starts just as a track began again after a break: the track's first
    /// packet is off the grid of the ones before the break, and nothing comes before
    /// it to make up the difference. All of the clip's sound was that much early.
    #[test]
    fn a_clip_that_starts_with_a_track_s_first_packet_keeps_its_sound_in_time() {
        let ring = ring_with(&[(100.0, 10), (103.0, 100)]);
        let from = 103.01;
        let cut = ring.cut(secs(from), secs(104.0)).unwrap();
        let before: u64 = cut
            .packets
            .iter()
            .take_while(|p| p.filler)
            .map(|p| u64::from(p.frames))
            .sum();
        let at = (before as f64 - f64::from(cut.skip)) / 48_000.0;
        assert!((from + at - 103.0).abs() < 1.5 / 48_000.0, "{at}");
    }

    #[test]
    fn a_hole_between_sessions_is_filled_and_later_times_stay_exact() {
        // Session one until ~101 s, session two from 101.5 s off the first's grid.
        let ring = ring_with(&[(100.0, 47), (101.5, 100)]);
        let cut = ring.cut(secs(100.5), secs(103.0)).unwrap();
        assert!(cut.fillers() >= 20, "{}", cut.fillers());
        // Session two's first packet sits at exactly 101.5 s.
        let mut frames = 0u64;
        for p in &cut.packets {
            if !p.filler && frames > 48_000 / 2 {
                break;
            }
            frames += u64::from(p.frames);
        }
        let start = 100.5 - f64::from(cut.skip) / 48_000.0;
        let real: Vec<f64> = {
            let mut t = start;
            let mut out = Vec::new();
            for p in &cut.packets {
                if !p.filler {
                    out.push(t);
                }
                t += f64::from(p.frames) / 48_000.0;
            }
            out
        };
        assert!(
            real.iter().any(|t| (t - 101.5).abs() < 1.0 / 48_000.0),
            "{real:?}"
        );
    }

    #[test]
    fn an_empty_range_is_silence_and_an_empty_ring_is_nothing() {
        let ring = ring_with(&[(100.0, 10)]);
        let cut = ring.cut(secs(200.0), secs(201.0)).unwrap();
        assert_eq!(cut.fillers(), cut.packets.len());
        assert!(cut.frames() >= u64::from(cut.skip) + 48_000);
        let empty = AudioRing::new(Duration::from_secs(10));
        assert!(empty.cut(secs(1.0), secs(2.0)).is_none());
    }

    #[test]
    fn a_cut_taken_once_the_newest_audio_arrives_has_no_silence_at_its_end() {
        // The clip ends at 103 s; at the press the track has reached only ~102.95 s.
        let mut ring = ring_with(&[(100.0, 138)]);
        let (from, to) = (secs(101.0), secs(103.0));
        assert!(!ring.reaches(to));
        let at_press = ring.cut(from, to).unwrap();
        let trailing = at_press
            .packets
            .iter()
            .rev()
            .take_while(|p| p.filler)
            .count();
        assert_eq!(trailing, 3, "about 60 ms of filler at the end");

        for k in 138..141 {
            ring.push(packet(100.0, k), Arc::from(vec![1000u16; 4]));
        }
        assert!(ring.reaches(to));
        let later = ring.cut(from, to);
        let kept = at_press.clone().or_later(later.clone());
        assert_eq!(kept.fillers(), 0);
        assert_eq!(Some(kept), later);
        assert_eq!(
            at_press.frames(),
            ring.cut(from, to).unwrap().frames(),
            "the same range, the same length"
        );
    }

    #[test]
    fn a_later_cut_that_lost_audio_is_not_taken() {
        let mut ring = ring_with(&[(100.0, 138)]);
        let (from, to) = (secs(101.0), secs(103.0));
        let at_press = ring.cut(from, to).unwrap();
        ring.clear(); // the buffer started over during the wait
        for k in 200..210 {
            ring.push(packet(100.0, k), Arc::from(vec![1000u16; 4]));
        }
        assert_eq!(at_press.clone().or_later(ring.cut(from, to)), at_press);
        assert_eq!(at_press.clone().or_later(None), at_press);
        assert!(!AudioRing::new(Duration::from_secs(1)).reaches(to));
    }

    #[test]
    fn old_packets_age_out_and_a_new_stream_clears() {
        let mut ring = AudioRing::new(Duration::from_secs(5));
        ring.begin(INFO, Arc::from(vec![0u8; 8]));
        for k in 0..1000 {
            ring.push(packet(0.0, k), Arc::from(vec![0u16; 4]));
        }
        let (span, _) = ring.stats();
        assert!(span <= Duration::from_millis(5050), "{span:?}");
        assert!(
            !ring.push(packet(0.0, 3), Arc::from(vec![0u16; 4])),
            "time only moves forward"
        );
        let stereo_aac = AudioInfo {
            codec: AudioCodec::Aac,
            bitrate: 160_000,
            ..INFO
        };
        assert!(ring.begin(stereo_aac, Arc::from(vec![0u8; 8])));
        assert_eq!(ring.stats().1, 0);
    }
}
