//! The welcome's questions, and the settings recommended from their answers and from
//! what this PC is made of. Pure: rules, not measurements.

use glint_core::config::{AppTrack, Config, EncoderChoice, Preset};
use glint_core::ipc::Status;
use glint_core::media::Codec;
use glint_ui::strings as s;

use crate::field::{CODECS, Field};
use crate::settings::Section;
use crate::system::{list_app, memory_text};

/// What this PC is made of, as Windows names it; what it does not say is empty or 0.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pc {
    /// The graphics card, the one with the most memory of its own.
    pub graphics: String,
    /// The processor.
    pub processor: String,
    /// The memory installed, GB.
    pub memory_gb: u32,
}

/// The recommendations' ground: the PC, its main display and its encoders.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// What it is made of.
    pub pc: Pc,
    /// The main display's size, pixels, once the service has said it.
    pub display: Option<(u32, u32)>,
    /// Whether the graphics card encodes video, once the service has said it.
    pub hardware: Option<bool>,
}

impl Facts {
    /// What `status` and `pc` say.
    pub fn of(pc: &Pc, status: Option<&Status>) -> Self {
        let offers = status.map(|s| s.encoders.as_slice()).unwrap_or_default();
        let processor = [EncoderChoice::Software, EncoderChoice::X264];
        Self {
            pc: pc.clone(),
            display: status
                .and_then(|s| s.displays.first())
                .map(|d| (d.width, d.height)),
            hardware: (!offers.is_empty())
                .then(|| offers.iter().any(|o| !processor.contains(&o.choice))),
        }
    }
}

/// Where clips go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sent {
    /// To friends, on Discord.
    #[default]
    Discord,
    /// Onto YouTube.
    YouTube,
    /// Nowhere.
    Kept,
}

/// What matters most.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum First {
    /// The game's frame rate.
    Frames,
    /// Both alike.
    #[default]
    Balanced,
    /// The clip's picture.
    Picture,
}

/// The lengths a good moment is offered in, seconds.
const MOMENTS: [u32; 4] = [15, 30, 60, 120];

/// Whose voices are in them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Voices {
    /// Nobody's: the game alone.
    None,
    /// The user's.
    #[default]
    Mine,
    /// The user's and their friends'.
    All,
}

/// The program friends are heard in.
const CALLS: &str = "Discord.exe";

/// The welcome's questions, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Question {
    /// Where the clips go.
    Sent,
    /// What matters most.
    First,
    /// How long a good moment is.
    Moment,
    /// When the save keys are pressed.
    When,
    /// Whose voices are in them.
    Voice,
    /// Whether the clips of a game are looked at after it.
    Review,
}

impl Question {
    /// Every question.
    pub const ALL: [Question; 6] = [
        Self::Sent,
        Self::First,
        Self::Moment,
        Self::When,
        Self::Voice,
        Self::Review,
    ];

    /// It, asked.
    pub fn asked(self) -> &'static str {
        match self {
            Self::Sent => s::ASK_SENT,
            Self::First => s::ASK_FIRST,
            Self::Moment => s::ASK_MOMENT,
            Self::When => s::ASK_WHEN,
            Self::Voice => s::ASK_VOICE,
            Self::Review => s::ASK_REVIEW,
        }
    }

    /// Its answers' words.
    pub fn words(self) -> Vec<String> {
        match self {
            Self::Sent => [s::DISCORD, s::YOUTUBE, s::NOWHERE]
                .map(str::to_owned)
                .into(),
            Self::First => [s::FRAME_RATE, s::BALANCED, s::QUALITY]
                .map(str::to_owned)
                .into(),
            Self::Moment => MOMENTS.map(seconds).into(),
            Self::When => [s::WHEN_AFTER, s::WHEN_DURING].map(str::to_owned).into(),
            Self::Voice => [s::VOICE_NONE, s::VOICE_MINE, s::VOICE_ALL]
                .map(str::to_owned)
                .into(),
            Self::Review => [s::YES, s::NO].map(str::to_owned).into(),
        }
    }
}

fn seconds(n: u32) -> String {
    format!("{n} {}", s::SECONDS)
}

/// The answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answers {
    sent: Sent,
    first: First,
    /// Seconds.
    moment: u32,
    /// The keys are pressed as it happens, not once it is over.
    during: bool,
    voices: Voices,
    review: bool,
}

impl Default for Answers {
    fn default() -> Self {
        Self::from(&Config::default())
    }
}

impl From<&Config> for Answers {
    /// The answers `config` already gives; the rest as most would.
    fn from(config: &Config) -> Self {
        let near = |m: &u32| m.abs_diff(config.save.seconds);
        Self {
            sent: Sent::default(),
            first: First::default(),
            moment: MOMENTS.into_iter().min_by_key(near).unwrap_or(30),
            during: config.save.after,
            voices: match (config.audio.mic.enabled, hears_calls(config)) {
                (false, _) => Voices::None,
                (true, false) => Voices::Mine,
                (true, true) => Voices::All,
            },
            review: config.system.review,
        }
    }
}

impl Answers {
    /// Which of `question`'s answers is chosen.
    pub fn chosen(&self, question: Question) -> usize {
        match question {
            Question::Sent => self.sent as usize,
            Question::First => self.first as usize,
            Question::Moment => MOMENTS.iter().position(|m| *m == self.moment).unwrap_or(0),
            Question::When => usize::from(self.during),
            Question::Voice => self.voices as usize,
            Question::Review => usize::from(!self.review),
        }
    }

    /// Answers `question` with its `i`th answer; one it does not have changes nothing.
    pub fn choose(&mut self, question: Question, i: usize) {
        match question {
            Question::Sent => {
                let all = [Sent::Discord, Sent::YouTube, Sent::Kept];
                self.sent = all.get(i).copied().unwrap_or(self.sent);
            }
            Question::First => {
                let all = [First::Frames, First::Balanced, First::Picture];
                self.first = all.get(i).copied().unwrap_or(self.first);
            }
            Question::Moment => self.moment = MOMENTS.get(i).copied().unwrap_or(self.moment),
            Question::When => self.during = i == 1,
            Question::Voice => {
                let all = [Voices::None, Voices::Mine, Voices::All];
                self.voices = all.get(i).copied().unwrap_or(self.voices);
            }
            Question::Review => self.review = i == 0,
        }
    }
}

/// Whether `config` records the program friends are heard in.
fn hears_calls(config: &Config) -> bool {
    let calls = |a: &AppTrack| a.exe.trim().eq_ignore_ascii_case(CALLS);
    config.audio.apps.iter().any(calls)
}

/// A setting that is recommended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Topic {
    /// The height recorded at.
    Height,
    /// Frames a second.
    Fps,
    /// How hard the encoder works.
    Preset,
    /// The video codec.
    Codec,
    /// How much the replay buffer holds.
    Buffer,
    /// The most memory it takes.
    Memory,
    /// How long a clip the save keys make.
    Length,
    /// The mic.
    Mic,
    /// Friends' voices, on a track of their own.
    Friends,
    /// Each clip put on the clipboard.
    Copy,
    /// A clip goes on after its press.
    After,
    /// The clips of a game are shown after it.
    Review,
}

impl Topic {
    /// Its name, as in Settings.
    pub fn name(self) -> &'static str {
        match self {
            Self::Height => s::RESOLUTION,
            Self::Fps => s::FRAME_RATE,
            Self::Preset => s::PRESET,
            Self::Codec => s::CODEC,
            Self::Buffer => s::BUFFER,
            Self::Memory => s::MEMORY,
            Self::Length => s::CLIP_LENGTH,
            Self::Mic => s::MIC,
            Self::Friends => s::DISCORD,
            Self::Copy => s::COPY,
            Self::After => s::AFTER,
            Self::Review => s::REVIEW,
        }
    }

    /// Its value in `config`: a number, a place in its list, or 0 and 1 for off and on.
    fn read(self, config: &Config) -> u32 {
        let e = &config.encode;
        let place = |at: Option<usize>| at.unwrap_or(0) as u32;
        match self {
            Self::Height => e.height,
            Self::Fps => e.fps,
            Self::Preset => place(Preset::ALL.iter().position(|p| *p == e.preset)),
            Self::Codec => place(CODECS.iter().position(|c| *c == e.codec)),
            Self::Buffer => config.buffer.seconds,
            Self::Memory => config.buffer.max_mb,
            Self::Length => config.save.seconds,
            Self::Mic => u32::from(config.audio.mic.enabled),
            Self::Friends => u32::from(hears_calls(config)),
            Self::Copy => u32::from(config.save.copy),
            Self::After => u32::from(config.save.after),
            Self::Review => u32::from(config.system.review),
        }
    }

    fn write(self, config: &mut Config, value: u32) {
        let e = &mut config.encode;
        let place = value as usize;
        match self {
            Self::Height => e.height = value,
            Self::Fps => e.fps = value,
            Self::Preset => e.preset = Preset::ALL.get(place).copied().unwrap_or(e.preset),
            Self::Codec => e.codec = CODECS.get(place).copied().unwrap_or(e.codec),
            Self::Buffer => config.buffer.seconds = value,
            Self::Memory => config.buffer.max_mb = value,
            Self::Length => config.save.seconds = value,
            Self::Mic => config.audio.mic.enabled = value > 0,
            Self::Friends if value > 0 => {
                list_app(config, CALLS.to_owned());
            }
            Self::Friends => {}
            Self::Copy => config.save.copy = value > 0,
            Self::After => config.save.after = value > 0,
            Self::Review => config.system.review = value > 0,
        }
    }

    /// `value` in words.
    pub fn word(self, value: u32) -> String {
        let v = f64::from(value);
        match self {
            Self::Height => Field::Height.text(v),
            Self::Fps => Field::Fps.text(v),
            Self::Preset => Field::Preset.text(v),
            Self::Codec => Field::Codec.text(v),
            Self::Memory => memory_text(value),
            Self::Length | Self::Buffer => seconds(value),
            Self::Mic | Self::Friends | Self::Copy | Self::After | Self::Review => {
                if value > 0 { s::ON } else { s::OFF }.to_owned()
            }
        }
    }

    /// What it is offered at beside what it is and what is recommended, on a display
    /// `lines` high.
    fn offered(self, lines: u32) -> Vec<u32> {
        match self {
            Self::Height => [1440, 1080, 720]
                .into_iter()
                .filter(|h| *h < lines)
                .collect(),
            Self::Fps => vec![30, 60],
            Self::Preset => vec![0, 1, 2],
            Self::Codec | Self::Buffer => Vec::new(),
            Self::Memory => vec![512, 1024, 2048],
            Self::Length => MOMENTS.into(),
            Self::Mic | Self::Friends | Self::Copy | Self::After | Self::Review => vec![0, 1],
        }
    }
}

/// One setting recommended: what it is, what it becomes and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// The setting.
    pub topic: Topic,
    /// What it is.
    pub was: u32,
    /// What it becomes.
    pub to: u32,
    /// What it may be changed to instead, in order; `was` and `to` among them.
    pub options: Vec<u32>,
    /// Why.
    pub why: String,
}

impl Change {
    /// Which of its options it becomes.
    pub fn chosen(&self) -> usize {
        let to = self.options.iter().position(|o| *o == self.to);
        to.unwrap_or(0)
    }
}

/// `name` as it is spoken of: without its marks, its clock and what it is.
pub fn tidy(name: &str) -> String {
    let plain = name
        .replace("(R)", "")
        .replace("(TM)", "")
        .replace("(tm)", "");
    let ends = [" @ ", " with ", " CPU", " Processor"];
    let end = ends.iter().filter_map(|e| plain.find(e)).min();
    let words = plain[..end.unwrap_or(plain.len())].split_whitespace();
    let words = words.filter(|w| !w.ends_with("-Core"));
    words.collect::<Vec<_>>().join(" ")
}

/// Fills a sentence's gap.
fn with(sentence: &str, word: u32) -> String {
    sentence.replace("{}", &word.to_string())
}

/// What to change in `config` for these `facts` and `answers`: only what differs, each
/// with its reason. What is not known is not guessed at, so nothing rests on it.
pub fn recommend(config: &Config, facts: &Facts, answers: Answers) -> Vec<Change> {
    let software = facts.hardware == Some(false);
    let lines = facts.display.map_or(0, |(_, h)| h);
    let first = answers.first;
    let mut wanted: Vec<(Topic, u32, String)> = Vec::new();
    let mut want = |topic, to, why: String| wanted.push((topic, to, why));

    // The size recorded at.
    if lines > 0 {
        let (to, why) = if software && lines > 720 {
            (720, s::WHY_PIXELS_PROCESSOR.to_owned())
        } else if first == First::Frames && lines > 1080 {
            (1080, s::WHY_PIXELS_GAME.to_owned())
        } else if answers.sent == Sent::Discord && first != First::Picture && lines > 1080 {
            (1080, with(s::WHY_PIXELS_SENT, lines))
        } else if first == First::Balanced && lines >= 2160 {
            (1440, with(s::WHY_PIXELS_BIG, lines))
        } else {
            (0, with(s::WHY_PIXELS_ALL, lines))
        };
        want(Topic::Height, to, why);
    }
    // Its rate: never lowered but for the processor's or the game's sake.
    let fps = config.encode.fps;
    if software {
        want(Topic::Fps, fps.min(30), s::WHY_FRAMES_PROCESSOR.to_owned());
    } else if first == First::Frames {
        want(Topic::Fps, 60, s::WHY_FRAMES_GAME.to_owned());
    } else if facts.hardware == Some(true) {
        want(Topic::Fps, fps.max(60), s::WHY_FRAMES_SMOOTH.to_owned());
    }
    // How hard the encoder works.
    let (preset, why) = match first {
        _ if software => (Preset::Speed, s::WHY_PRESET_PROCESSOR),
        First::Frames => (Preset::Speed, s::WHY_PRESET_GAME),
        First::Balanced => (Preset::Balanced, s::WHY_PRESET_BALANCED),
        First::Picture => (Preset::Quality, s::WHY_PRESET_PICTURE),
    };
    let place = Preset::ALL.iter().position(|p| *p == preset);
    want(Topic::Preset, place.unwrap_or(1) as u32, why.to_owned());
    // HEVC and AV1 do not play everywhere; a clip that stays may be either.
    if answers.sent != Sent::Kept {
        let h264 = CODECS.iter().position(|c| *c == Codec::H264);
        want(
            Topic::Codec,
            h264.unwrap_or(0) as u32,
            s::WHY_CODEC.to_owned(),
        );
    }
    let memory = facts.pc.memory_gb;
    if (1..=8).contains(&memory) {
        let most = config.buffer.max_mb.min(512);
        want(Topic::Memory, most, with(s::WHY_MEMORY, memory));
    }
    let holds = config.buffer.seconds.max(answers.moment);
    want(Topic::Buffer, holds, s::WHY_BUFFER.to_owned());
    want(Topic::Length, answers.moment, s::WHY_LENGTH.to_owned());
    let voice = answers.voices != Voices::None;
    let why = if voice { s::WHY_MIC_ON } else { s::WHY_MIC_OFF };
    want(Topic::Mic, u32::from(voice), why.to_owned());
    if answers.voices == Voices::All {
        want(Topic::Friends, 1, s::WHY_FRIENDS.to_owned());
    }
    let (after, why) = if answers.during {
        (1, with(s::WHY_AFTER, config.save.after_seconds))
    } else {
        (0, s::WHY_AFTER_NOT.to_owned())
    };
    want(Topic::After, after, why);
    let why = if answers.review {
        s::WHY_REVIEW
    } else {
        s::WHY_REVIEW_NOT
    };
    want(Topic::Review, u32::from(answers.review), why.to_owned());
    if answers.sent == Sent::Discord {
        want(Topic::Copy, 1, s::WHY_COPY.to_owned());
    }

    wanted
        .into_iter()
        .filter_map(|(topic, to, why)| {
            let was = topic.read(config);
            let mut options = topic.offered(lines);
            options.extend([was, to]);
            options.sort_unstable();
            options.dedup();
            (was != to).then_some(Change {
                topic,
                was,
                to,
                options,
                why,
            })
        })
        .collect()
}

/// Makes `changes` in `config`, and says which sections to write.
pub fn make(config: &mut Config, changes: &[Change]) -> Vec<Section> {
    let was = config.clone();
    for change in changes {
        change.topic.write(config, change.to);
    }
    let c = config.clone();
    let sections = [
        (c.encode != was.encode).then_some(Section::Encode(c.encode)),
        (c.buffer != was.buffer).then_some(Section::Buffer(c.buffer)),
        (c.save != was.save).then_some(Section::Save(c.save)),
        (c.audio != was.audio).then_some(Section::Audio(c.audio)),
        (c.system != was.system).then_some(Section::System(c.system)),
    ];
    sections.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PC with a card that encodes, 32 GB and a display `lines` high.
    fn good(lines: u32) -> Facts {
        Facts {
            pc: Pc {
                memory_gb: 32,
                ..Pc::default()
            },
            display: Some((lines * 16 / 9, lines)),
            hardware: Some(true),
        }
    }

    fn answers(sent: Sent, first: First) -> Answers {
        Answers {
            sent,
            first,
            ..Answers::default()
        }
    }

    /// What is recommended, by setting.
    fn told(config: &Config, facts: &Facts, answers: Answers) -> Vec<(Topic, u32)> {
        let changes = recommend(config, facts, answers);
        changes.iter().map(|c| (c.topic, c.to)).collect()
    }

    #[test]
    fn a_good_pc_whose_clips_stay_needs_nothing() {
        let kept = answers(Sent::Kept, First::Balanced);
        assert_eq!(told(&Config::default(), &good(1080), kept), []);
        assert_eq!(told(&Config::default(), &good(1440), kept), []);
        // Nor does one nothing is known of.
        assert_eq!(told(&Config::default(), &Facts::default(), kept), []);
    }

    #[test]
    fn the_answers_and_the_pc_each_have_their_say() {
        use Topic::{After, Copy, Fps, Friends, Height, Length, Memory, Mic, Preset, Review};
        let config = Config::default();
        let sent = answers(Sent::Discord, First::Balanced);
        assert_eq!(
            told(&config, &good(1440), sent),
            [(Height, 1080), (Copy, 1)]
        );
        let game = answers(Sent::Kept, First::Frames);
        assert_eq!(
            told(&config, &good(1440), game),
            [(Height, 1080), (Preset, 0)]
        );
        let picture = answers(Sent::YouTube, First::Picture);
        assert_eq!(told(&config, &good(2160), picture), [(Preset, 2)]);
        let mut balanced = answers(Sent::YouTube, First::Balanced);
        assert_eq!(told(&config, &good(2160), balanced), [(Height, 1440)]);
        balanced.choose(Question::Moment, 2);
        balanced.choose(Question::Voice, 0);
        assert_eq!(
            told(&config, &good(1080), balanced),
            [(Length, 60), (Mic, 0)]
        );
        // Friends too, pressed as it happens, and looked back on.
        let mut all = answers(Sent::Kept, First::Balanced);
        all.choose(Question::Voice, 2);
        all.choose(Question::When, 1);
        all.choose(Question::Review, 0);
        assert_eq!(
            told(&config, &good(1080), all),
            [(Friends, 1), (After, 1), (Review, 1)]
        );
        // An old laptop: the processor encodes, and there is little memory.
        let old = Facts {
            pc: Pc {
                memory_gb: 8,
                ..Pc::default()
            },
            hardware: Some(false),
            ..good(1080)
        };
        let kept = answers(Sent::Kept, First::Picture);
        assert_eq!(
            told(&config, &old, kept),
            [(Height, 720), (Fps, 30), (Preset, 0), (Memory, 512)]
        );
    }

    /// What the user set beyond the rules is not taken back for nothing, and a codec
    /// that does not play everywhere is only when clips are sent.
    #[test]
    fn what_was_set_is_kept_where_no_answer_is_against_it() {
        let mut config = Config::default();
        config.encode.fps = 120;
        config.encode.codec = Codec::Hevc;
        config.save.copy = true;
        let kept = answers(Sent::Kept, First::Balanced);
        assert_eq!(told(&config, &good(1440), kept), []);
        let game = answers(Sent::YouTube, First::Frames);
        let told = told(&config, &good(1080), game);
        assert!(told.contains(&(Topic::Fps, 60)) && told.contains(&(Topic::Codec, 0)));
    }

    /// Every change says why, with its gap filled, and offers what it was and what it
    /// becomes; made, nothing is left to change, and only what changed is written.
    #[test]
    fn a_change_says_why_and_once_made_nothing_is_left() {
        let every = [First::Frames, First::Balanced, First::Picture];
        for sent in [Sent::Discord, Sent::YouTube, Sent::Kept] {
            for (first, lines) in every.into_iter().flat_map(|f| [(f, 1080), (f, 2160)]) {
                for (hardware, memory_gb) in [(true, 32), (false, 8)] {
                    let mut facts = good(lines);
                    facts.hardware = Some(hardware);
                    facts.pc.memory_gb = memory_gb;
                    let mut answers = answers(sent, first);
                    answers.choose(Question::Moment, 3);
                    answers.choose(Question::Voice, usize::from(memory_gb > 8) * 2);
                    answers.choose(Question::When, 1);
                    answers.choose(Question::Review, 0);
                    let mut config = Config::default();
                    let changes = recommend(&config, &facts, answers);
                    for c in &changes {
                        assert!(!c.why.is_empty() && !c.why.contains("{}"), "{c:?}");
                        assert!(c.options.contains(&c.was) && c.options.contains(&c.to));
                        assert!(c.options.len() <= 4, "{c:?}");
                    }
                    make(&mut config, &changes);
                    assert_eq!(recommend(&config, &facts, answers), []);
                    assert_eq!(config.clone().sanitized(), config, "all within limits");
                }
            }
        }
        let mut config = Config::default();
        let sent = answers(Sent::Discord, First::Balanced);
        let changes = recommend(&config, &good(1080), sent);
        let written = make(&mut config, &changes);
        assert_eq!(written, [Section::Save(config.save.clone())]);
    }

    /// A moment longer than the buffer holds is kept whole.
    #[test]
    fn the_buffer_holds_the_longest_moment() {
        let mut config = Config::default();
        config.buffer.seconds = 60;
        let mut answers = answers(Sent::Kept, First::Balanced);
        answers.choose(Question::Moment, 3);
        let told = told(&config, &good(1080), answers);
        assert_eq!(told, [(Topic::Buffer, 120), (Topic::Length, 120)]);
    }

    #[test]
    fn a_part_is_named_as_it_is_spoken_of() {
        for (name, tidied) in [
            (
                "AMD Ryzen 7 7800X3D 8-Core Processor           ",
                "AMD Ryzen 7 7800X3D",
            ),
            (
                "Intel(R) Core(TM) i7-9700K CPU @ 3.60GHz",
                "Intel Core i7-9700K",
            ),
            (
                "AMD Ryzen 5 5600G with Radeon Graphics",
                "AMD Ryzen 5 5600G",
            ),
            ("NVIDIA GeForce RTX 4070", "NVIDIA GeForce RTX 4070"),
            ("", ""),
        ] {
            assert_eq!(tidy(name), tidied);
        }
    }

    #[test]
    fn what_the_service_says_of_the_pc_is_read() {
        use glint_core::ipc::{Display, EncoderOffer};
        let pc = Pc::default();
        assert_eq!(Facts::of(&pc, None).hardware, None);
        assert_eq!(Facts::of(&pc, Some(&Status::default())).hardware, None);
        let mut status = Status {
            displays: vec![Display {
                width: 2560,
                height: 1440,
                ..Display::default()
            }],
            encoders: vec![EncoderOffer {
                choice: EncoderChoice::Software,
                codecs: vec![Codec::H264],
            }],
            ..Status::default()
        };
        let facts = Facts::of(&pc, Some(&status));
        assert_eq!(
            (facts.display, facts.hardware),
            (Some((2560, 1440)), Some(false))
        );
        status.encoders[0].choice = EncoderChoice::Nvidia;
        assert_eq!(Facts::of(&pc, Some(&status)).hardware, Some(true));
    }
}
