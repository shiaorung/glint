//! Textures items draw from (bind group 3): the glyph atlas, pictures and fields. Glyphs are
//! packed once into an R8 atlas on shelves; pictures and fields are uploaded once per key and
//! dropped after going unused for a while, or sooner when the undrawn ones hold too much.

use std::collections::HashMap;
use std::time::Duration;

use cosmic_text::CacheKey;

use crate::scene::{Field, Picture};
use crate::text::Fonts;

/// Atlas side, texels.
const ATLAS: u32 = 2048;
/// Frames a picture may go undrawn before its texture is released.
pub(super) const KEEP_FRAMES: u64 = 120;
/// What the pictures not drawn in a frame may hold on the GPU after it; past it the
/// longest undrawn go first. A live preview sends each frame under a new key, so
/// without this every frame of it stayed for `KEEP_FRAMES` frames: 330 MB at the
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

struct Uploaded {
    group: wgpu::BindGroup,
    used: u64,
    /// The texture's size; 0 for a texture that is not this cache's (a video frame).
    bytes: u64,
}

pub(super) struct Content {
    pub layout: wgpu::BindGroupLayout,
    pub none: wgpu::BindGroup,
    atlas: wgpu::Texture,
    atlas_group: wgpu::BindGroup,
    shelf: (u32, u32, u32),
    glyphs: HashMap<CacheKey, Option<Slot>>,
    pictures: HashMap<u64, Uploaded>,
    frame: u64,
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
            shelf: (0, 0, 0),
            glyphs: HashMap::new(),
            pictures: HashMap::new(),
            frame: 0,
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
    pub(crate) fn begin(&mut self) {
        self.frame += 1;
        self.staged = 0;
        if self.shelf.1 > ATLAS * 3 / 4 {
            self.glyphs.clear();
            self.shelf = (0, 0, 0);
        }
    }

    /// Ends a frame: pictures unused for a while, or past what the undrawn may hold,
    /// are released.
    pub(crate) fn end(&mut self) {
        let pictures = self.pictures.iter().map(|(k, u)| (*k, u.used, u.bytes));
        for key in released(pictures, self.frame) {
            self.pictures.remove(&key);
        }
    }

    /// The glyph's slot, rasterized and packed on first use. `None` for glyphs with
    /// no ink (spaces) or when the atlas is full.
    pub(crate) fn glyph(
        &mut self,
        queue: &wgpu::Queue,
        fonts: &mut Fonts,
        key: CacheKey,
    ) -> Option<Slot> {
        if let Some(slot) = self.glyphs.get(&key) {
            return *slot;
        }
        let slot = fonts.mask(key).and_then(|mask| {
            if mask.width == 0 || mask.height == 0 {
                return None;
            }
            let (w, h) = (mask.width, mask.height);
            let (mut x, mut y, mut row) = self.shelf;
            if x + w + 1 > ATLAS {
                x = 0;
                y += row + 1;
                row = 0;
            }
            if y + h + 1 > ATLAS {
                return None;
            }
            write(queue, &self.atlas, (x, y), (w, h), 1, &mask.alpha);
            self.shelf = (x + w + 1, y, row.max(h));
            Some(Slot {
                x,
                y,
                w,
                h,
                left: mask.left,
                top: mask.top,
            })
        });
        self.glyphs.insert(key, slot);
        slot
    }

    /// Draws `texture` wherever a picture with `key` is drawn: a decoded video frame
    /// that lives on the GPU already. Its bind group is made once; it stays
    /// while drawn, like any picture.
    pub(crate) fn external(&mut self, device: &wgpu::Device, key: u64, texture: &wgpu::Texture) {
        let frame = self.frame;
        if let Some(uploaded) = self.pictures.get_mut(&key) {
            uploaded.used = frame;
            return;
        }
        let group = group(device, &self.layout, texture);
        self.pictures.insert(
            key,
            Uploaded {
                group,
                used: frame,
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
        let frame = self.frame;
        if let Some(uploaded) = self.pictures.get_mut(&picture.key) {
            uploaded.used = frame;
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
                bytes,
            },
        );
    }
}

/// Which of `pictures` (key, frame last drawn, bytes) go at the end of `frame`: those
/// undrawn for more than `KEEP_FRAMES`, then the longest undrawn while the undrawn
/// hold more than `IDLE_BYTES`. Ties go by key, so the choice is the same every run.
fn released(pictures: impl Iterator<Item = (u64, u64, u64)>, frame: u64) -> Vec<u64> {
    let mut idle: Vec<(u64, u64, u64)> = pictures.filter(|&(_, used, _)| used < frame).collect();
    idle.sort_unstable_by_key(|&(key, used, _)| (used, key));
    let mut held: u64 = idle.iter().map(|&(_, _, bytes)| bytes).sum();
    let mut gone = Vec::new();
    for (key, used, bytes) in idle {
        if frame - used <= KEEP_FRAMES && held <= IDLE_BYTES {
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

    #[test]
    fn a_picture_drawn_this_frame_stays_whatever_it_holds() {
        let drawn = [(1, 500, 64 * MB), (2, 500, 64 * MB)];
        assert!(released(drawn.into_iter(), 500).is_empty());
    }

    #[test]
    fn an_undrawn_picture_goes_after_the_frames_it_may_wait() {
        let pictures = [
            (1, 500 - KEEP_FRAMES, MB),
            (2, 499 - KEEP_FRAMES, MB),
            (3, 499, MB),
        ];
        assert_eq!(released(pictures.into_iter(), 500), vec![2]);
    }

    #[test]
    fn past_what_the_undrawn_may_hold_the_longest_undrawn_go_first() {
        // A live preview: each frame under a new key, half what the undrawn may
        // hold, drawn once.
        let frames: Vec<_> = (0..10)
            .map(|n| (100 + n, 490 + n, IDLE_BYTES / 2))
            .collect();
        // The newest is drawn this frame; of the rest, the two newest fit.
        let gone = released(frames.into_iter(), 499);
        assert_eq!(gone, (100..107).collect::<Vec<_>>());
    }

    #[test]
    fn a_frame_from_elsewhere_holds_nothing_here() {
        let pictures = [(1, 498, 0), (2, 497, 0), (3, 499, IDLE_BYTES)];
        assert!(released(pictures.into_iter(), 500).is_empty());
    }
}
