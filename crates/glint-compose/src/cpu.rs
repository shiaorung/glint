//! The compositor on the CPU, over [`Bgra`] frames: the reference the GPU compositor
//! is checked against, and the one tests and the self-test use on any OS.
//!
//! Each output pixel is sampled at its center from the layer's texture coordinates,
//! with the output's downscale filter ([`crate::filter`]); masks and borders come
//! from [`crate::mask`]. Layers blend over black
//! with straight alpha. A turned layer covers the pixels round its turned
//! corners, each turned back into the layer's frame before the same math.

use std::sync::Arc;

use glint_core::config::ScaleFilter;
use glint_core::media::Bgra;
use glint_core::scene::Layer;

use crate::{ComposeError, Compositor, Inputs, Live};
use crate::{filter, mask};

/// Composites on the CPU.
#[derive(Clone, Copy, Debug, Default)]
pub struct CpuCompositor {
    /// How scaled pictures are resampled.
    pub filter: ScaleFilter,
}

/// Draws one layer of `image` into `out` (a `frame`-sized BGRA buffer of floats).
fn draw(out: &mut [[f32; 3]], frame: (u32, u32), layer: &Layer, image: &Bgra, how: ScaleFilter) {
    let dest = layer.dest;
    if dest.w <= 0.0 || dest.h <= 0.0 {
        return;
    }
    // The pixels round its corners as drawn, a pixel over for the antialiasing.
    let corners = layer.corners_of(layer.dest);
    let xs = corners.map(|c| c.0);
    let ys = corners.map(|c| c.1);
    let lo = |v: [f32; 4]| v.into_iter().fold(f32::INFINITY, f32::min) - 1.0;
    let hi = |v: [f32; 4]| v.into_iter().fold(f32::NEG_INFINITY, f32::max) + 1.0;
    let x0 = lo(xs).floor().max(0.0) as u32;
    let y0 = lo(ys).floor().max(0.0) as u32;
    let x1 = (hi(xs).ceil().max(0.0) as u32).min(frame.0);
    let y1 = (hi(ys).ceil().max(0.0) as u32).min(frame.1);
    let half = (dest.w / 2.0, dest.h / 2.0);
    let (cx, cy) = dest.center();
    let border_rgb = [
        f32::from(layer.border_rgba[2]) / 255.0,
        f32::from(layer.border_rgba[1]) / 255.0,
        f32::from(layer.border_rgba[0]) / 255.0,
    ];
    let border_alpha = f32::from(layer.border_rgba[3]) / 255.0;
    let (sw, sh) = (image.width as f32, image.height as f32);
    let uv = layer.uv;
    // Source pixels under one output pixel, along the layer's own axes.
    let scale = (
        (uv.u1 - uv.u0).abs() * sw / dest.w,
        (uv.v1 - uv.v0).abs() * sh / dest.h,
    );
    for y in y0..y1 {
        for x in x0..x1 {
            let (px, py) = layer.unturned((x as f32 + 0.5, y as f32 + 0.5));
            let d = mask::distance(layer.shape, (px - cx, py - cy), half, layer.radius);
            let alpha = mask::coverage(d) * layer.opacity;
            if alpha <= 0.0 {
                continue;
            }
            let u = uv.u0 + (px - dest.x) / dest.w * (uv.u1 - uv.u0);
            let v = uv.v0 + (py - dest.y) / dest.h * (uv.v1 - uv.v0);
            let s = filter::sample(image, how, u * sw, v * sh, scale);
            let edge = mask::border(d, layer.border) * border_alpha;
            let alpha = alpha * (s[3] + (1.0 - s[3]) * edge);
            let pixel = &mut out[(y * frame.0 + x) as usize];
            for c in 0..3 {
                let color = s[c] + (border_rgb[c] - s[c]) * edge;
                pixel[c] += (color - pixel[c]) * alpha;
            }
        }
    }
}

impl Compositor for CpuCompositor {
    type Image = Bgra;

    fn compose(
        &mut self,
        frame: (u32, u32),
        layers: &[Layer],
        live: &Live<'_, Bgra>,
        inputs: &Inputs<'_>,
    ) -> Result<Bgra, ComposeError> {
        let mut out = vec![[0.0f32; 3]; (frame.0 * frame.1) as usize];
        for layer in layers {
            let image = match (inputs.of(layer), live.of(layer, inputs.sources)) {
                (Some(stamped), _) => &stamped.value,
                (None, Some(image)) => image,
                (None, None) => continue,
            };
            draw(&mut out, frame, layer, image, self.filter);
        }
        let to_byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let data: Vec<u8> = out
            .iter()
            .flat_map(|p| [to_byte(p[0]), to_byte(p[1]), to_byte(p[2]), 255])
            .collect();
        Ok(Bgra {
            width: frame.0,
            height: frame.1,
            data: Arc::from(data),
        })
    }
}
