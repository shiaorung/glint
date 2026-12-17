//! The replay buffer: a ring of encoded packets, cut only at keyframes, with
//! an age cap and a memory cap.
//!
//! Packets are grouped into GOPs (a keyframe and the packets that depend on it), and
//! whole GOPs leave from the old end, so whatever the buffer holds always starts on a
//! keyframe and any snapshot of it decodes from its first packet.

use std::collections::VecDeque;
use std::time::Duration;

use crate::clock::Timestamp;
use crate::media::{Packet, StreamInfo};
use crate::sidecar::Game;

/// How much the buffer keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Keep at least this much history when memory allows.
    pub max_age: Duration,
    /// Never hold more than this many bytes, except for the newest GOP, which always
    /// stays so the buffer is never empty while a stream runs.
    pub max_bytes: usize,
}

/// Buffer contents at a glance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Time from the first buffered packet to the end of the last one.
    pub span: Duration,
    /// Bytes of video held.
    pub bytes: usize,
    /// Packets held.
    pub packets: usize,
    /// GOPs held.
    pub gops: usize,
}

/// A copy of the buffer's last seconds, ready to mux. Shares packet data with the
/// buffer, so taking one copies no video.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// The stream the packets belong to.
    pub info: StreamInfo,
    /// Packets in order. The first is a keyframe.
    pub packets: Vec<Packet>,
    /// What was asked for.
    pub requested: Duration,
    /// What the packets cover, first packet to the end of the last.
    pub span: Duration,
    /// Which game the packets came from, in order: each game and how many packets
    /// of it follow. A game appears again only after another came between.
    pub games: Vec<(Game, usize)>,
}

impl Snapshot {
    /// Whether the buffer held less than was asked for (the save's short-buffer
    /// variant). Half a frame of slack absorbs nanosecond rounding of
    /// frame times.
    pub fn is_short(&self) -> bool {
        self.span + self.info.frame_duration() / 2 < self.requested
    }

    /// The snapshot cut where its game changes, each part with its game, oldest
    /// first. One game is one part, the snapshot itself, its last frame
    /// held across any break as before. With more, a part covers its own
    /// packets only, its first to the end of its last: the frame held across a break
    /// between two games, a picture of neither, is in neither. Each part starts on a
    /// keyframe, because a GOP never holds two games. A part asked for what it holds;
    /// if the buffer held less than the whole request, the oldest part carries the
    /// difference, since that is where the footage ran out.
    pub fn by_game(&self) -> Vec<(Game, Snapshot)> {
        match self.games.as_slice() {
            [] => return vec![(Game::default(), self.clone())],
            [(game, _)] => return vec![(game.clone(), self.clone())],
            _ => {}
        }
        let frame = self.info.frame_duration();
        let mut missing = if self.is_short() {
            self.requested.saturating_sub(self.span)
        } else {
            Duration::ZERO
        };
        let mut rest = self.packets.as_slice();
        let mut parts = Vec::with_capacity(self.games.len());
        for (game, count) in &self.games {
            let (packets, after) = rest.split_at((*count).min(rest.len()));
            rest = after;
            let (Some(first), Some(last)) = (packets.first(), packets.last()) else {
                continue;
            };
            let span = (last.time + frame).saturating_since(first.time);
            parts.push((
                game.clone(),
                Snapshot {
                    info: self.info,
                    packets: packets.to_vec(),
                    requested: span + std::mem::take(&mut missing),
                    span,
                    games: vec![(game.clone(), packets.len())],
                },
            ));
        }
        parts
    }
}

#[derive(Debug)]
struct Gop {
    packets: Vec<Packet>,
    /// When each packet reached the buffer, on the clock saves are pressed on.
    /// Never runs backwards.
    arrived: Vec<Timestamp>,
    bytes: usize,
    /// The game its packets came from.
    game: Game,
}

impl Gop {
    fn start(&self) -> Timestamp {
        self.packets.first().map_or(Timestamp::ZERO, |p| p.time)
    }

    /// When its last frame stops showing.
    fn end(&self, frame: Duration) -> Timestamp {
        self.packets
            .last()
            .map_or(Timestamp::ZERO, |p| p.time + frame)
    }
}

/// The ring itself. Not thread-safe; the service wraps it in a mutex.
#[derive(Debug)]
pub struct RingBuffer {
    limits: Limits,
    info: Option<StreamInfo>,
    gops: VecDeque<Gop>,
    bytes: usize,
    packets: usize,
    /// The game packets pushed now come from.
    game: Game,
}

impl RingBuffer {
    /// An empty buffer.
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            info: None,
            gops: VecDeque::new(),
            bytes: 0,
            packets: 0,
            game: Game::default(),
        }
    }

    /// Packets pushed from now on come from `game`. A GOP never holds
    /// two games: after a change, packets wait for the next keyframe.
    pub fn from_game(&mut self, game: Game) {
        self.game = game;
    }

    /// Changes the caps. Takes effect on the next push.
    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
        self.evict();
    }

    /// The stream the buffer holds, if any.
    pub fn info(&self) -> Option<StreamInfo> {
        self.info
    }

    /// The frame size of the packets held; `None` when it holds none.
    pub fn held_size(&self) -> Option<(u32, u32)> {
        let info = self.info.filter(|_| self.packets > 0)?;
        Some((info.width, info.height))
    }

    /// Starts an encoder session producing `info`. A different stream (codec, size or
    /// rate) cannot share a file with the old one, so the old packets go now. The
    /// same stream carries the buffer on however long the break: a restarted encoder
    /// or the next game continues it, and what is older than the age cap leaves as
    /// new packets arrive. Returns whether it cleared.
    pub fn begin(&mut self, info: StreamInfo) -> bool {
        let cleared = self.info.is_some_and(|old| old != info) && !self.gops.is_empty();
        if self.info != Some(info) {
            self.clear();
            self.info = Some(info);
        }
        cleared
    }

    /// Drops every packet, and the room they took. The stream description stays.
    pub fn clear(&mut self) {
        self.gops = VecDeque::new();
        self.bytes = 0;
        self.packets = 0;
    }

    /// Appends a packet that reached the buffer at its own time, as
    /// [`Self::push_at`].
    pub fn push(&mut self, packet: Packet) -> bool {
        let arrived = packet.time;
        self.push_at(packet, arrived)
    }

    /// Appends a packet that reached the buffer at `arrived`, on the clock saves are
    /// pressed on. Packets before the first keyframe cannot be decoded and
    /// are dropped, as are a new game's before its first; so is a packet older than
    /// the newest one held, because time on one stream only moves forward. Returns
    /// whether the packet was kept.
    pub fn push_at(&mut self, packet: Packet, arrived: Timestamp) -> bool {
        if self.info.is_none() {
            return false;
        }
        if let Some(last) = self.gops.back().and_then(|g| g.packets.last())
            && packet.time <= last.time
        {
            return false;
        }
        let arrived = self
            .gops
            .back()
            .and_then(|g| g.arrived.last())
            .map_or(arrived, |last| arrived.max(*last));
        let size = packet.data.len();
        if packet.keyframe {
            self.gops.push_back(Gop {
                packets: vec![packet],
                arrived: vec![arrived],
                bytes: size,
                game: self.game.clone(),
            });
        } else if let Some(gop) = self.gops.back_mut().filter(|g| g.game == self.game) {
            gop.packets.push(packet);
            gop.arrived.push(arrived);
            gop.bytes += size;
        } else {
            return false;
        }
        self.bytes += size;
        self.packets += 1;
        self.evict();
        true
    }

    fn evict(&mut self) {
        let (Some(newest), Some(info)) = (self.newest_time(), self.info) else {
            return;
        };
        let frame = info.frame_duration();
        while self.gops.len() > 1 {
            // Age: drop the oldest GOP once its last frame stopped showing max_age
            // before the newest, so the buffer never holds less history than
            // promised. On a steady stream that is when the next GOP covers max_age;
            // across a break it is as soon as the GOP before it is out of range.
            let aged = self
                .gops
                .front()
                .is_some_and(|old| newest.saturating_since(old.end(frame)) >= self.limits.max_age);
            let over_memory = self.bytes > self.limits.max_bytes;
            if !(aged || over_memory) {
                break;
            }
            if let Some(old) = self.gops.pop_front() {
                self.bytes -= old.bytes;
                self.packets -= old.packets.len();
            }
        }
    }

    fn newest_time(&self) -> Option<Timestamp> {
        self.gops
            .back()
            .and_then(|g| g.packets.last())
            .map(|p| p.time)
    }

    fn end(&self) -> Option<Timestamp> {
        let frame = self.info?.frame_duration();
        self.newest_time().map(|t| t + frame)
    }

    /// What the buffer holds now.
    pub fn stats(&self) -> Stats {
        let span = match (self.gops.front(), self.end()) {
            (Some(first), Some(end)) => end.saturating_since(first.start()),
            _ => Duration::ZERO,
        };
        Stats {
            span,
            bytes: self.bytes,
            packets: self.packets,
            gops: self.gops.len(),
        }
    }

    /// The last `requested` of video, starting on the newest keyframe that still gives
    /// at least that much. If the buffer is shorter, everything it holds. `None` when
    /// it holds nothing.
    pub fn snapshot(&self, requested: Duration) -> Option<Snapshot> {
        let last = self.gops.len().checked_sub(1)?;
        self.cut(requested, last, self.gops[last].packets.len())
    }

    /// The snapshot [`Self::snapshot`] gave at `at`: the packets that had
    /// reached the buffer by then, as [`Self::push_at`] stamped them, so a save
    /// handled late still ends at its press. What left the buffer since is not in
    /// it. `None` when nothing held had arrived by then.
    pub fn snapshot_at(&self, requested: Duration, at: Timestamp) -> Option<Snapshot> {
        let last = self
            .gops
            .iter()
            .rposition(|g| g.arrived.first().is_some_and(|a| *a <= at))?;
        let count = self.gops[last].arrived.partition_point(|a| *a <= at);
        self.cut(requested, last, count)
    }

    /// The last `requested` of video ending with the first `count` packets of GOP
    /// `last`, starting on the newest keyframe that still gives at least that much.
    fn cut(&self, requested: Duration, last: usize, count: usize) -> Option<Snapshot> {
        let info = self.info?;
        let frame = info.frame_duration();
        let end = self
            .gops
            .get(last)?
            .packets
            .get(count.checked_sub(1)?)?
            .time
            + frame;
        // Half a frame of slack: frame times are whole nanoseconds, so a keyframe
        // exactly `requested` back can land a nanosecond late.
        let want_start = Timestamp::from_nanos(
            end.as_nanos()
                .saturating_sub(u64::try_from(requested.as_nanos()).unwrap_or(u64::MAX)),
        ) + frame / 2;
        let first = self.first_covering(want_start, frame).min(last);
        let before: usize = self.gops.range(first..last).map(|g| g.packets.len()).sum();
        let packets: Vec<Packet> = self
            .gops
            .range(first..=last)
            .flat_map(|g| g.packets.iter().cloned())
            .take(before + count)
            .collect();
        let start = packets.first()?.time;
        let games = self.games_of(first, packets.len());
        Some(Snapshot {
            info,
            packets,
            requested,
            span: end.saturating_since(start),
            games,
        })
    }

    /// The games of `count` packets from GOP `first` on, as [`Snapshot::games`].
    fn games_of(&self, first: usize, count: usize) -> Vec<(Game, usize)> {
        let mut games: Vec<(Game, usize)> = Vec::new();
        let mut left = count;
        for gop in self.gops.iter().skip(first) {
            if left == 0 {
                break;
            }
            let n = gop.packets.len().min(left);
            left -= n;
            match games.last_mut() {
                Some((game, run)) if *game == gop.game => *run += n,
                _ => games.push((gop.game.clone(), n)),
            }
        }
        games
    }

    /// The GOP a cut starting at `from` begins with: the newest one starting at or
    /// before it, else the oldest held. One that stopped showing before `from`, as
    /// the last before a break does, would add only the break, so the cut starts
    /// after it.
    fn first_covering(&self, from: Timestamp, frame: Duration) -> usize {
        match self.gops.iter().rposition(|g| g.start() <= from) {
            Some(i) if self.gops[i].end(frame) <= from => (i + 1).min(self.gops.len() - 1),
            Some(i) => i,
            None => 0,
        }
    }

    /// The packets covering `from` to `to`: from the newest keyframe at or before
    /// `from` (or the oldest one held) through the last packet before `to`. For a
    /// stream cut to another stream's range, like the camera to a clip. `None` when
    /// no packet held falls inside the range.
    pub fn range(&self, from: Timestamp, to: Timestamp) -> Option<Snapshot> {
        let info = self.info?;
        let first = self.first_covering(from, info.frame_duration());
        let packets: Vec<Packet> = self
            .gops
            .iter()
            .skip(first)
            .flat_map(|g| g.packets.iter())
            .take_while(|p| p.time < to)
            .cloned()
            .collect();
        let start = packets.first()?.time;
        let last = packets.last()?.time;
        if last < from {
            return None; // everything held ended before the range
        }
        let end = last + info.frame_duration();
        let games = self.games_of(first, packets.len());
        Some(Snapshot {
            info,
            packets,
            requested: to.saturating_since(from),
            span: end.saturating_since(start),
            games,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Limits, RingBuffer};
    use crate::clock::Timestamp;
    use crate::media::{Codec, Color, ColorRange, ColorSpace, Packet, StreamInfo};
    use crate::sidecar::Game;
    use std::sync::Arc;
    use std::time::Duration;

    const INFO: StreamInfo = StreamInfo {
        codec: Codec::Hevc,
        width: 64,
        height: 64,
        fps: 10,
        color: Color {
            space: ColorSpace::Rec709,
            range: ColorRange::Limited,
        },
    };

    fn packet(frame: u64, size: usize) -> Packet {
        Packet {
            time: Timestamp::from_nanos(frame * 100_000_000),
            keyframe: frame.is_multiple_of(10),
            data: Arc::from(vec![frame as u8; size]),
        }
    }

    fn ring_of(age_s: u64, max_bytes: usize) -> RingBuffer {
        let mut ring = RingBuffer::new(Limits {
            max_age: Duration::from_secs(age_s),
            max_bytes,
        });
        ring.begin(INFO);
        ring
    }

    #[test]
    fn the_held_size_is_the_stream_s_only_while_it_holds_packets() {
        let mut ring = ring_of(10, usize::MAX);
        assert_eq!(ring.held_size(), None);
        ring.push(packet(0, 4));
        assert_eq!(ring.held_size(), Some((64, 64)));
        ring.clear();
        assert_eq!(ring.held_size(), None, "a cleared buffer holds no frame");
    }

    #[test]
    fn drops_packets_until_the_first_keyframe() {
        let mut ring = ring_of(10, usize::MAX);
        let delta = Packet {
            keyframe: false,
            ..packet(1, 4)
        };
        assert!(!ring.push(delta));
        assert!(ring.push(packet(10, 4)));
        assert_eq!(ring.stats().packets, 1);
    }

    #[test]
    fn age_cap_keeps_at_least_the_promised_history_in_whole_gops() {
        let mut ring = ring_of(3, usize::MAX);
        for frame in 0..100 {
            ring.push(packet(frame, 10));
        }
        let stats = ring.stats();
        // 10 s of frames at 10 fps with 1 s GOPs: at least 3 s, at most 3 s + one GOP.
        assert!(stats.span >= Duration::from_secs(3), "{stats:?}");
        assert!(stats.span < Duration::from_secs(5), "{stats:?}");
        let snap = ring.snapshot(Duration::from_secs(60)).unwrap();
        assert!(snap.packets[0].keyframe);
        assert_eq!(stats.bytes, stats.packets * 10);
    }

    #[test]
    fn memory_cap_drops_old_gops_but_never_the_newest() {
        let mut ring = ring_of(1000, 250);
        for frame in 0..100 {
            ring.push(packet(frame, 10));
        }
        let stats = ring.stats();
        assert!(stats.bytes <= 250, "{stats:?}");
        assert!(stats.gops >= 1);
        // One GOP bigger than the cap still stays.
        let mut tiny = ring_of(1000, 5);
        for frame in 0..15 {
            tiny.push(packet(frame, 10));
        }
        assert_eq!(tiny.stats().gops, 1);
        assert!(tiny.snapshot(Duration::from_secs(1)).unwrap().packets[0].keyframe);
    }

    #[test]
    fn snapshot_starts_on_a_keyframe_and_covers_the_request() {
        let mut ring = ring_of(60, usize::MAX);
        for frame in 0..=95 {
            ring.push(packet(frame, 1));
        }
        // End is frame 96 (9.6 s). 3 s back is 6.6 s; newest keyframe at or before it is 6.0 s.
        let snap = ring.snapshot(Duration::from_secs(3)).unwrap();
        assert!(snap.packets[0].keyframe);
        assert_eq!(snap.packets[0].time, Timestamp::from_nanos(6_000_000_000));
        assert_eq!(snap.span, Duration::from_millis(3600));
        assert!(!snap.is_short());
        // Asking for more than exists gives everything, marked short.
        let all = ring.snapshot(Duration::from_secs(30)).unwrap();
        assert_eq!(all.packets.len(), 96);
        assert!(all.is_short());
    }

    /// When frame `frame` reached the buffer in the tests of `snapshot_at`: 50 ms
    /// after its time.
    fn arrival(frame: u64) -> Timestamp {
        Timestamp::from_nanos(frame * 100_000_000 + 50_000_000)
    }

    /// A nanosecond before `t`.
    fn just_before(t: Timestamp) -> Timestamp {
        Timestamp::from_nanos(t.as_nanos() - 1)
    }

    /// the snapshot at a moment is the one the buffer gave then, whatever
    /// reached it since; before anything arrived there is none.
    #[test]
    fn a_snapshot_at_a_moment_is_the_one_the_buffer_gave_then() {
        let mut ring = ring_of(60, usize::MAX);
        for frame in 0..60 {
            ring.push_at(packet(frame, 1), arrival(frame));
        }
        let early = ring.snapshot_at(Duration::from_secs(3), just_before(arrival(0)));
        assert_eq!(early, None);
        for held in 1..=60 {
            let mut then = ring_of(60, usize::MAX);
            for frame in 0..held {
                then.push(packet(frame, 1));
            }
            for requested in [1500, 3000, 10_000].map(Duration::from_millis) {
                for at in [arrival(held - 1), just_before(arrival(held))] {
                    assert_eq!(
                        ring.snapshot_at(requested, at),
                        then.snapshot(requested),
                        "{held} frames held, {requested:?} asked"
                    );
                }
            }
        }
        assert_eq!(
            ring.snapshot_at(Duration::from_secs(3), arrival(99)),
            ring.snapshot(Duration::from_secs(3))
        );
    }

    /// what left the buffer since the moment is not in its snapshot, which
    /// then starts on the oldest keyframe held.
    #[test]
    fn a_snapshot_at_a_moment_lacks_what_left_the_buffer_since() {
        let mut ring = ring_of(2, usize::MAX);
        for frame in 0..50 {
            ring.push_at(packet(frame, 1), arrival(frame));
        }
        let snap = ring
            .snapshot_at(Duration::from_secs(3), arrival(29))
            .unwrap();
        let oldest = ring.snapshot(Duration::from_secs(60)).unwrap().packets[0].time;
        assert_eq!(snap.packets[0].time, oldest);
        assert_eq!(snap.packets.last().unwrap().time, packet(29, 1).time);
        assert!(snap.is_short());
    }

    /// an arrival earlier than the last one held counts as that one, so a
    /// later packet is never cut before an earlier one.
    #[test]
    fn arrivals_never_run_backwards() {
        let mut ring = ring_of(60, usize::MAX);
        ring.push_at(packet(0, 1), arrival(5));
        ring.push_at(packet(1, 1), arrival(1));
        let at = |t| {
            ring.snapshot_at(Duration::from_secs(3), t)
                .map(|s| s.packets.len())
        };
        assert_eq!((at(arrival(4)), at(arrival(5))), (None, Some(2)));
    }

    #[test]
    fn same_stream_keeps_packets_and_a_new_stream_clears_them() {
        let mut ring = ring_of(60, usize::MAX);
        for frame in 0..20 {
            ring.push(packet(frame, 1));
        }
        assert!(
            !ring.begin(INFO),
            "a restarted encoder with the same stream keeps the buffer"
        );
        assert_eq!(ring.stats().packets, 20);
        let other = StreamInfo { width: 128, ..INFO };
        assert!(ring.begin(other));
        assert_eq!(ring.stats().packets, 0);
        assert!(ring.snapshot(Duration::from_secs(1)).is_none());
    }

    /// A failure seen live: a game closed, another started 17
    /// minutes later with the same stream, and the buffer reported 1,095 s against a
    /// 120 s cap because one stale GOP stayed in front of the new session. The buffer
    /// now carries on across any break, and age takes what is out of range.
    #[test]
    fn a_new_session_carries_the_buffer_on_and_age_takes_what_is_out_of_range() {
        let mut ring = ring_of(120, usize::MAX);
        for frame in 0..20 {
            ring.push(packet(frame, 1));
        }
        // Restarted half a second after the end (2.0 s), on a keyframe as encoders
        // start: continues.
        assert!(!ring.begin(INFO));
        assert!(ring.push(Packet {
            keyframe: true,
            ..packet(25, 1)
        }));
        assert_eq!(ring.stats().packets, 21);
        // The next game's first packet comes 17 minutes later: everything before it
        // stopped showing more than 120 s back.
        assert!(!ring.begin(INFO));
        assert_eq!(ring.stats().packets, 21, "saveable until then");
        assert!(ring.push(packet(10_250, 1)));
        let stats = ring.stats();
        assert_eq!(stats.packets, 1);
        assert_eq!(stats.span, Duration::from_millis(100));
        // A long gap inside one session keeps what is in range too.
        assert!(ring.push(packet(10_300, 1)));
        assert_eq!(ring.stats().packets, 2);
    }

    /// The next game after a 3 s break: both games stay, and a cut that would start
    /// inside the break starts after it, not on the GOP before it.
    #[test]
    fn a_break_in_range_stays_and_a_cut_inside_it_starts_after_it() {
        let mut ring = ring_of(10, usize::MAX);
        for frame in 0..20 {
            ring.push(packet(frame, 1));
        }
        assert!(!ring.begin(INFO));
        for frame in 50..70 {
            ring.push(packet(frame, 1));
        }
        let stats = ring.stats();
        assert_eq!(stats.packets, 40);
        assert_eq!(stats.span, Duration::from_secs(7));
        // 6 s back from the end (7 s) is 1 s: the second GOP, across the break.
        let across = ring.snapshot(Duration::from_secs(6)).unwrap();
        assert_eq!(across.packets[0].time, packet(10, 1).time);
        assert_eq!(across.packets.len(), 30);
        assert!(!across.is_short());
        // 4 s back is 3 s, inside the break.
        let after = ring.snapshot(Duration::from_secs(4)).unwrap();
        assert_eq!(after.packets[0].time, packet(50, 1).time);
        assert_eq!(after.packets.len(), 20);
        assert!(after.is_short());
        let cut = ring.range(packet(30, 1).time, packet(60, 1).time).unwrap();
        assert_eq!(cut.packets[0].time, packet(50, 1).time);
        // At 12 s the first game's GOPs stopped showing 10 s or more before: gone.
        assert!(ring.push(packet(120, 1)));
        let stats = ring.stats();
        assert_eq!((stats.gops, stats.packets), (3, 21));
    }

    fn game(name: &str) -> Game {
        Game {
            name: name.into(),
            exe: format!("{name}.exe"),
        }
    }

    /// each GOP knows its game. A cut across a switch parts at the switch;
    /// each part is its game's packets only, the break between them in neither.
    #[test]
    fn a_cut_across_a_game_switch_parts_by_game_and_leaves_the_break_out() {
        let mut ring = ring_of(60, usize::MAX);
        ring.from_game(game("One"));
        for frame in 0..25 {
            ring.push(packet(frame, 1));
        }
        // Two starts 1.5 s later; its first packet that is no keyframe waits.
        ring.from_game(game("Two"));
        assert!(
            !ring.push(Packet {
                keyframe: false,
                ..packet(39, 1)
            }),
            "a GOP never holds two games"
        );
        for frame in 40..70 {
            ring.push(packet(frame, 1));
        }
        let snap = ring.snapshot(Duration::from_secs(60)).unwrap();
        assert_eq!(snap.games, [(game("One"), 25), (game("Two"), 30)]);
        let parts = snap.by_game();
        assert_eq!(parts.len(), 2);
        let (one, two) = (&parts[0].1, &parts[1].1);
        assert_eq!(parts[0].0, game("One"));
        assert_eq!(
            (one.packets.len(), one.span),
            (25, Duration::from_millis(2500))
        );
        assert_eq!(parts[1].0, game("Two"));
        assert_eq!((two.packets.len(), two.span), (30, Duration::from_secs(3)));
        assert!(two.packets[0].keyframe);
        // The buffer held 7 s of the 60 asked: the 53 s it lacked were before One.
        assert_eq!(one.requested, Duration::from_millis(55_500));
        assert_eq!(two.requested, two.span);
        // 5 s asked and held: One's last half second and Two's 3 s, neither short;
        // the 1.5 s between them is a picture of neither.
        let held = ring.snapshot(Duration::from_secs(5)).unwrap();
        assert!(!held.is_short());
        let spans: Vec<(Duration, Duration)> = held
            .by_game()
            .iter()
            .map(|(_, part)| (part.span, part.requested))
            .collect();
        let half = Duration::from_millis(500);
        let three = Duration::from_secs(3);
        assert_eq!(spans, [(half, half), (three, three)]);
        // Every packet is in exactly one part.
        let joined: Vec<Packet> = parts.iter().flat_map(|p| p.1.packets.clone()).collect();
        assert_eq!(joined, snap.packets);
        // A cut inside Two's time is one part, as is a range.
        assert_eq!(
            ring.snapshot(Duration::from_secs(2))
                .unwrap()
                .by_game()
                .len(),
            1
        );
        let range = ring.range(packet(10, 1).time, packet(45, 1).time).unwrap();
        assert_eq!(range.games, [(game("One"), 15), (game("Two"), 5)]);
    }

    /// One game across a break stays one part, its last frame held across the break
    /// as it should; so does a game that comes back after another (three
    /// parts, two of them its own).
    #[test]
    fn one_game_across_a_break_is_one_part() {
        let mut ring = ring_of(60, usize::MAX);
        ring.from_game(game("One"));
        for frame in (0..20).chain(50..70) {
            ring.push(packet(frame, 1));
        }
        let whole = ring.snapshot(Duration::from_secs(60)).unwrap();
        assert_eq!(whole.by_game(), [(game("One"), whole.clone())]);
        assert_eq!(whole.span, Duration::from_secs(7));
        ring.from_game(game("Two"));
        for frame in 80..90 {
            ring.push(packet(frame, 1));
        }
        ring.from_game(game("One"));
        for frame in 90..100 {
            ring.push(packet(frame, 1));
        }
        let names: Vec<String> = ring
            .snapshot(Duration::from_secs(60))
            .unwrap()
            .by_game()
            .into_iter()
            .map(|(g, _)| g.name)
            .collect();
        assert_eq!(names, ["One", "Two", "One"]);
    }

    #[test]
    fn a_range_starts_on_the_keyframe_before_it_and_stops_before_its_end() {
        let mut ring = ring_of(60, usize::MAX);
        for frame in 0..100 {
            ring.push(packet(frame, 1));
        }
        let at = |s: f64| Timestamp::from_nanos((s * 1e9) as u64);
        // 3.45 s to 5.05 s: keyframe at 3.0 s, last packet 5.0 s.
        let cut = ring.range(at(3.45), at(5.05)).unwrap();
        assert_eq!(cut.packets[0].time, at(3.0));
        assert!(cut.packets[0].keyframe);
        assert_eq!(cut.packets.last().unwrap().time, at(5.0));
        assert_eq!(cut.packets.len(), 21);
        // A range before everything held starts at the oldest keyframe.
        let early = ring.range(at(0.0), at(0.25)).unwrap();
        assert_eq!(early.packets.len(), 3);
        // A range after everything held has nothing in it.
        assert_eq!(ring.range(at(20.0), at(21.0)), None);
    }

    #[test]
    fn time_never_runs_backwards() {
        let mut ring = ring_of(60, usize::MAX);
        assert!(ring.push(packet(10, 1)));
        assert!(!ring.push(packet(10, 1)));
        assert!(!ring.push(packet(5, 1)));
        assert!(ring.push(packet(11, 1)));
    }

    #[test]
    fn nanosecond_rounding_does_not_cost_a_gop() {
        // 30 fps: frame times are whole nanoseconds, so 4 s back from the end lands a
        // nanosecond after the keyframe at 2 s.
        let info = StreamInfo { fps: 30, ..INFO };
        let mut ring = RingBuffer::new(Limits {
            max_age: Duration::from_secs(60),
            max_bytes: usize::MAX,
        });
        ring.begin(info);
        for i in 0..180u64 {
            ring.push(Packet {
                time: Timestamp::from_nanos(i * 1_000_000_000 / 30),
                keyframe: i % 30 == 0,
                data: Arc::from(vec![0u8; 1]),
            });
        }
        let snap = ring.snapshot(Duration::from_secs(4)).unwrap();
        assert_eq!(snap.packets[0].time, Timestamp::from_nanos(2_000_000_000));
        assert!(!snap.is_short());
    }
}
