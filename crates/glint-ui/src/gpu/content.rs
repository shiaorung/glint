//! Textures items draw from (bind group 3): the glyph atlas, pictures and fields. Glyphs are
//! packed once into an R8 atlas on shelves; pictures and fields are uploaded once per key and
//! dropped after going unused for a while, or sooner when the undrawn ones hold too much.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use cosmic_text::CacheKey;

use glint_core::clock::Timestamp;

use crate::scene::{Field, Picture};
use crate::text::{Fonts, GlyphMask};

/// Atlas side, texels.
const ATLAS: u32 = 2048;
/// A picture undrawn is kept this long, or for [`KEEP_FRAMES`], whichever is
/// longer: a tab left and come back to within it shows its pictures at once at any
/// refresh rate (120 frames alone are a third of a second at 360 Hz).
pub(super) const KEEP: Duration = Duration::from_secs(2);
/// A picture undrawn is kept this many frames, or for [`KEEP`]: while little moves
/// the window draws seldom, and time alone would let its pictures go sooner.
const KEEP_FRAMES: u64 = 120;
/// What the pictures not drawn in a frame may hold on the GPU after it; past it the
/// longest undrawn go first. A live preview sends each frame under a new key, so
/// without this every frame of it stayed for [`KEEP`]: 330 MB at the
/// lightest preview, four times that at 1080p. A screenful of thumbnails
/// at 1440p still fits, for a tab left and come back to.
const IDLE_BYTES: u64 = 32 * 1024 * 1024;
/// What new pictures may stage for upload before the GPU takes them in: past it, the
/// staged ones are submitted and waited for. The driver keeps what a burst staged
/// after it is done: a screenful of thumbnails at 1440p staged at once left 45 MB
/// more held, against nothing at this size and no slower a frame.
const STAGE_BYTES: u64 = 8 * 1024 * 1024;
/// The longest a batch is waited for. Its copy takes well under a millisecond; a
/// GPU that does not answer in this long is resetting, and the frame goes on with
/// the batch still staged rather than hold the window still.
const STAGE_WAIT: Duration = Duration::from_millis(100);

/// Where a glyph sits in the atlas, and its placement from the pen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Slot {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub left: i32,
    pub top: i32,
}

/// Which texture a run of instances draws from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bind {
    /// Nothing (the 1x1 texture).
    None,
    /// The glyph atlas.
    Atlas,
    /// A picture or a field by key.
    Picture(u64),
}

/// A glyph and its place in the atlas.
type Placed = (Slot, Arc<GlyphMask>);

/// Where the next glyph goes: the atlas is filled in rows, a texel between glyphs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Shelf {
    x: u32,
    y: u32,
    /// The tallest glyph on this row.
    height: u32,
}

impl Shelf {
    /// A place for a glyph `w` by `h`, if there is room.
    fn place(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if self.x + w + 1 > ATLAS {
            *self = Self {
                x: 0,
                y: self.y + self.height + 1,
                height: 0,
            };
        }
        if self.y + h + 1 > ATLAS || w + 1 > ATLAS {
            return None;
        }
        let at = (self.x, self.y);
        self.x += w + 1;
        self.height = self.height.max(h);
        Some(at)
    }
}

/// A piece of a row of the atlas.
struct Row {
    at: (u32, u32),
    size: (u32, u32),
    alpha: Vec<u8>,
}

/// `fresh`, in the order placed, in as few writes as there are rows it is on, blank
/// between the glyphs. Each write takes 64 KB of memory however little it holds:
/// one a glyph took 25 MB for a page's first frame.
fn rows(fresh: &[Placed]) -> Vec<Row> {
    let mut out = Vec::new();
    for row in fresh.chunk_by(|a, b| a.0.y == b.0.y) {
        let (first, last) = (row[0].0, row[row.len() - 1].0);
        let width = last.x + last.w - first.x;
        let height = row.iter().map(|(slot, _)| slot.h).max().unwrap_or(0);
        let mut alpha = vec![0; (width * height) as usize];
        for (slot, mask) in row {
            let lines = mask.alpha.chunks_exact(slot.w as usize);
            for (line, from) in lines.zip((slot.x - first.x..).step_by(width as usize)) {
                let from = from as usize;
                alpha[from..from + line.len()].copy_from_slice(line);
            }
        }
        out.push(Row {
            at: (first.x, first.y),
            size: (width, height),
            alpha,
        });
    }
    out
}

struct Uploaded {
    group: wgpu::BindGroup,
    /// The frame it was last drawn in, and when that frame showed.
    used: u64,
    at: Timestamp,
    /// The texture's size; 0 for a texture that is not this cache's (a video frame).
    bytes: u64,
}

pub(super) struct Content {
    pub layout: wgpu::BindGroupLayout,
    pub none: wgpu::BindGroup,
    atlas: wgpu::Texture,
    atlas_group: wgpu::BindGroup,
    shelf: Shelf,
    glyphs: HashMap<CacheKey, Option<Slot>>,
    /// The frame's new glyphs, placed and not yet in the atlas.
    fresh: Vec<Placed>,
    pictures: HashMap<u64, Uploaded>,
    frame: u64,
    /// When this frame shows.
    now: Timestamp,
    /// Bytes staged for upload since the GPU last took them in.
    staged: u64,
}

fn texture(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.0.max(1),
            height: size.1.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    texture: &wgpu::Texture,
) -> wgpu::BindGroup {
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("content"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&view),
        }],
    })
}

fn write(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    origin: (u32, u32),
    size: (u32, u32),
    bpp: u32,
    data: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: origin.0,
                y: origin.1,
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.0 * bpp),
            rows_per_image: Some(size.1),
        },
        wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
    );
}

impl Content {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("content"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let blank = texture(device, "none", (1, 1), wgpu::TextureFormat::Rgba8Unorm);
        write(queue, &blank, (0, 0), (1, 1), 4, &[0, 0, 0, 0]);
        let none = group(device, &layout, &blank);
        let atlas = texture(
            device,
            "glyphs",
            (ATLAS, ATLAS),
            wgpu::TextureFormat::R8Unorm,
        );
        let atlas_group = group(device, &layout, &atlas);
        Self {
            layout,
            none,
            atlas,
            atlas_group,
            shelf: Shelf::default(),
            glyphs: HashMap::new(),
            fresh: Vec::new(),
            pictures: HashMap::new(),
            frame: 0,
            now: Timestamp::ZERO,
            staged: 0,
        }
    }

    /// The bind group for a run.
    pub(crate) fn bind(&self, bind: Bind) -> &wgpu::BindGroup {
        match bind {
            Bind::None => &self.none,
            Bind::Atlas => &self.atlas_group,
            Bind::Picture(key) => self.pictures.get(&key).map_or(&self.none, |u| &u.group),
        }
    }

    /// Starts a frame. If the atlas is nearly full it starts over, so a frame never
    /// runs out of room halfway.
    pub(crate) fn begin(&mut self, now: Timestamp) {
        self.frame += 1;
        self.now = now;
        self.staged = 0;
        if self.shelf.y > ATLAS * 3 / 4 {
            self.forget_glyphs();
        }
    }

    /// Starts the atlas over: a glyph's key names its face by its place among the fonts
    /// loaded, so in other fonts it is another glyph's.
    pub(crate) fn forget_glyphs(&mut self) {
        self.glyphs.clear();
        self.shelf = Shelf::default();
    }

    /// Ends a frame: its new glyphs go to the atlas, and pictures unused for a while,
    /// or past what the undrawn may hold, are released.
    pub(crate) fn end(&mut self, queue: &wgpu::Queue) {
        for row in rows(&self.fresh) {
            write(queue, &self.atlas, row.at, row.size, 1, &row.alpha);
        }
        self.fresh.clear();
        let pictures = self
            .pictures
            .iter()
            .map(|(k, u)| (*k, u.used, u.at, u.bytes));
        for key in released(pictures, self.frame, self.now) {
            self.pictures.remove(&key);
        }
    }

    /// The glyph's slot, rasterized and packed on first use. `None` for glyphs with
    /// no ink (spaces) or when the atlas is full.
    pub(crate) fn glyph(&mut self, fonts: &mut Fonts, key: CacheKey) -> Option<Slot> {
        if let Some(slot) = self.glyphs.get(&key) {
            return *slot;
        }
        let slot = fonts.mask(key).and_then(|mask| {
            if mask.width == 0 || mask.height == 0 {
                return None;
            }
            let (w, h) = (mask.width, mask.height);
            let (x, y) = self.shelf.place(w, h)?;
            let slot = Slot {
                x,
                y,
                w,
                h,
                left: mask.left,
                top: mask.top,
            };
            self.fresh.push((slot, mask));
            Some(slot)
        });
        self.glyphs.insert(key, slot);
        slot
    }

    /// Draws `texture` wherever a picture with `key` is drawn: a decoded video frame
    /// that lives on the GPU already. Its bind group is made once; it stays
    /// while drawn, like any picture.
    pub(crate) fn external(&mut self, device: &wgpu::Device, key: u64, texture: &wgpu::Texture) {
        let (frame, now) = (self.frame, self.now);
        if let Some(uploaded) = self.pictures.get_mut(&key) {
            uploaded.used = frame;
            uploaded.at = now;
            return;
        }
        let group = group(device, &self.layout, texture);
        self.pictures.insert(
            key,
            Uploaded {
                group,
                used: frame,
                at: now,
                bytes: 0,
            },
        );
    }

    /// Makes sure `picture` is on the GPU.
    pub(crate) fn picture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        picture: &Picture,
    ) {
        let (frame, now) = (self.frame, self.now);
        if let Some(uploaded) = self.pictures.get_mut(&picture.key) {
            uploaded.used = frame;
            uploaded.at = now;
            return;
        }
        let (w, h) = (picture.width, picture.height);
        if w == 0 || h == 0 || picture.bgra.len() < (w * h * 4) as usize {
            return;
        }
        // Kept in the order it came: the GPU samples it as RGBA all the same, and
        // no frame is copied to swap its channels.
        self.upload(
            device,
            queue,
            picture.key,
            (w, h),
            &picture.bgra,
            wgpu::TextureFormat::Bgra8UnormSrgb,
        );
    }

    /// Uploads `field` once per key, in a linear format: its values read back as the
    /// numbers they are.
    pub(crate) fn field(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, field: &Field) {
        if let Some(uploaded) = self.pictures.get_mut(&field.key) {
            uploaded.used = self.frame;
            uploaded.at = self.now;
            return;
        }
        let (w, h) = (field.width, field.height);
        if w == 0 || h == 0 || field.rgba.len() < (w * h * 4) as usize {
            return;
        }
        self.upload(
            device,
            queue,
            field.key,
            (w, h),
            &field.rgba,
            wgpu::TextureFormat::Rgba8Unorm,
        );
    }

    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: u64,
        size: (u32, u32),
        pixels: &[u8],
        format: wgpu::TextureFormat,
    ) {
        let bytes = u64::from(size.0) * u64::from(size.1) * 4;
        if self.staged > 0 && self.staged + bytes > STAGE_BYTES {
            queue.submit([]);
            let _ = device.poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(STAGE_WAIT),
            });
            self.staged = 0;
        }
        self.staged += bytes;
        let tex = texture(device, "picture", size, format);
        write(queue, &tex, (0, 0), size, 4, pixels);
        let group = group(device, &self.layout, &tex);
        self.pictures.insert(
            key,
            Uploaded {
                group,
                used: self.frame,
                at: self.now,
                bytes,
            },
        );
    }
}

/// Which of `pictures` (key, frame last drawn, when that frame showed, bytes) go at
/// the end of `frame`, shown at `now`: those undrawn for more than both [`KEEP`]
/// and [`KEEP_FRAMES`], then the longest undrawn while the undrawn hold more than
/// `IDLE_BYTES`. Ties go by key, so the choice is the same every run.
fn released(
    pictures: impl Iterator<Item = (u64, u64, Timestamp, u64)>,
    frame: u64,
    now: Timestamp,
) -> Vec<u64> {
    let mut idle: Vec<(u64, u64, Timestamp, u64)> =
        pictures.filter(|&(_, used, _, _)| used < frame).collect();
    idle.sort_unstable_by_key(|&(key, used, _, _)| (used, key));
    let mut held: u64 = idle.iter().map(|&(_, _, _, bytes)| bytes).sum();
    let mut gone = Vec::new();
    for (key, used, at, bytes) in idle {
        let recent = frame - used <= KEEP_FRAMES || now.saturating_since(at) <= KEEP;
        if recent && held <= IDLE_BYTES {
            break;
        }
        held -= bytes;
        gone.push(key);
    }
    gone
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1024 * 1024;

    /// When frame `n` shows at `hz` frames a second.
    fn shown(n: u64, hz: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000_000 / hz)
    }

    /// Pictures as (key, frame last drawn, bytes) at 60 Hz.
    fn at_60(pictures: &[(u64, u64, u64)]) -> impl Iterator<Item = (u64, u64, Timestamp, u64)> {
        pictures
            .iter()
            .map(|&(k, used, b)| (k, used, shown(used, 60), b))
            .collect::<Vec<_>>()
            .into_iter()
    }

    /// A page's first frame has hundreds of new letters: they are written in rows,
    /// each where it was placed, over none already there.
    #[test]
    fn a_frame_s_new_letters_are_a_few_writes() {
        let mut shelf = Shelf::default();
        let mut atlas = vec![9u8; (ATLAS * ATLAS) as usize];
        let mut placed: Vec<Placed> = Vec::new();
        // Two frames: the second goes on where the first ended.
        for frame in [0..400u32, 400..450] {
            let fresh: Vec<Placed> = frame
                .map(|n| {
                    let (w, h) = (6 + n % 9, 8 + n % 13);
                    let (x, y) = shelf.place(w, h).expect("room");
                    let mask = GlyphMask {
                        left: 0,
                        top: 0,
                        width: w,
                        height: h,
                        alpha: (0..w * h).map(|i| ((i + n) % 250) as u8).collect(),
                    };
                    let (left, top) = (0, 0);
                    let slot = Slot {
                        x,
                        y,
                        w,
                        h,
                        left,
                        top,
                    };
                    (slot, Arc::new(mask))
                })
                .collect();
            let writes = rows(&fresh);
            assert!(writes.len() <= 4, "{} writes", writes.len());
            for row in writes {
                let (width, height) = (row.size.0 as usize, row.size.1 as usize);
                assert_eq!(row.alpha.len(), width * height);
                for (line, y) in row.alpha.chunks_exact(width).zip(row.at.1..) {
                    let at = (y * ATLAS + row.at.0) as usize;
                    atlas[at..at + width].copy_from_slice(line);
                }
            }
            placed.extend(fresh);
        }
        for (slot, mask) in &placed {
            for (line, y) in mask.alpha.chunks_exact(slot.w as usize).zip(slot.y..) {
                let at = (y * ATLAS + slot.x) as usize;
                assert_eq!(&atlas[at..at + line.len()], line, "{slot:?}");
            }
        }
        assert!(rows(&[]).is_empty());
    }

    #[test]
    fn a_picture_drawn_this_frame_stays_whatever_it_holds() {
        let drawn = [(1, 500, 64 * MB), (2, 500, 64 * MB)];
        assert!(released(at_60(&drawn), 500, shown(500, 60)).is_empty());
    }

    #[test]
    fn an_undrawn_picture_goes_after_the_time_it_may_wait() {
        let pictures = [(1, 380, MB), (2, 379, MB), (3, 499, MB)];
        assert_eq!(released(at_60(&pictures), 500, shown(500, 60)), vec![2]);
    }

    #[test]
    fn past_what_the_undrawn_may_hold_the_longest_undrawn_go_first() {
        // A live preview: each frame under a new key, half what the undrawn may
        // hold, drawn once.
        let frames: Vec<_> = (0..10)
            .map(|n| (100 + n, 490 + n, IDLE_BYTES / 2))
            .collect();
        // The newest is drawn this frame; of the rest, the two newest fit.
        let gone = released(at_60(&frames), 499, shown(499, 60));
        assert_eq!(gone, (100..107).collect::<Vec<_>>());
    }

    #[test]
    fn a_tab_left_for_a_second_at_360_hz_keeps_its_pictures() {
        // A screenful of thumbnails, last drawn 360 frames ago.
        let thumbnails = (0..48).map(|k| (k, 500 - 360, shown(500 - 360, 360), MB / 2));
        assert!(released(thumbnails, 500, shown(500, 360)).is_empty());
        // Past the time and the frames it may wait, they go.
        let thumbnails = (0..48).map(|k| (k, 1000 - 721, shown(1000 - 721, 360), MB / 2));
        assert_eq!(released(thumbnails, 1000, shown(1000, 360)).len(), 48);
    }

    #[test]
    fn a_tab_left_while_only_the_sky_moves_keeps_its_pictures() {
        // The sky alone draws 30 frames a second: three seconds is 90 frames.
        let thumbnails = (0..48).map(|k| (k, 1000 - 90, shown(1000 - 90, 30), MB / 2));
        assert!(released(thumbnails, 1000, shown(1000, 30)).is_empty());
        // Nothing drawn for a minute but this frame: one frame since.
        let thumbnails = (0..48).map(|k| (k, 999, shown(999, 30), MB / 2));
        let later = Timestamp::from_nanos(shown(999, 30).as_nanos() + 60_000_000_000);
        assert!(released(thumbnails, 1000, later).is_empty());
    }

    #[test]
    fn a_frame_from_elsewhere_holds_nothing_here() {
        let pictures = [(1, 498, 0), (2, 497, 0), (3, 499, IDLE_BYTES)];
        assert!(released(at_60(&pictures), 500, shown(500, 60)).is_empty());
    }
}
