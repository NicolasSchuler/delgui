//! Draws frames on the CPU, for the tests that look at pixels. A CI machine has
//! no GPU, and neither has a sandbox.
//!
//! It follows egui's own wgpu shader closely enough to compare colours: vertex
//! colour times a bilinear texture sample, blended premultiplied into an 8-bit
//! target in gamma space.

use std::collections::HashMap;

use egui::epaint::{ClippedPrimitive, ImageData, Mesh, Primitive, TextureId};
use egui::{Context, FullOutput, Id, Rect, TexturesDelta};

struct Texture {
    width: usize,
    height: usize,
    pixels: Vec<[f32; 4]>,
}

#[derive(Default)]
pub(super) struct Painter {
    textures: HashMap<TextureId, Texture>,
    freed: Vec<TextureId>,
}

/// Draw only this part of the window from now on and leave the rest black. The whole
/// of a large window takes this painter half a second.
pub(super) fn draw_only(ctx: &Context, part: Rect) {
    ctx.data_mut(|data| data.insert_temp(Id::new("painted part"), part));
}

/// Triangle corners are placed in 1/256 of a pixel, so that whether a pixel is
/// inside one is decided in whole numbers.
const SUBPIXELS: i64 = 256;

impl egui_kittest::TestRenderer for Painter {
    fn handle_delta(&mut self, delta: &mut TexturesDelta) {
        for id in self.freed.drain(..) {
            self.textures.remove(&id);
        }
        for (id, images) in delta.set.drain() {
            for change in images {
                let ImageData::Color(image) = &change.image;
                let [width, height] = image.size;
                let pixels: Vec<[f32; 4]> = image.pixels.iter().map(|c| c.to_array().map(f32::from)).collect();
                let Some([x, y]) = change.pos else {
                    self.textures.insert(id, Texture { width, height, pixels });
                    continue;
                };
                let texture = self.textures.get_mut(&id).expect("a patch follows its texture");
                for row in 0..height {
                    texture.pixels[(y + row) * texture.width + x..][..width].copy_from_slice(&pixels[row * width..][..width]);
                }
            }
        }
        // A freed texture is still used by the frame that freed it.
        self.freed.extend(delta.free.drain());
    }

    fn render(&mut self, ctx: &Context, output: &FullOutput) -> Result<image::RgbaImage, String> {
        let scale = ctx.pixels_per_point();
        let size = ctx.content_rect().size() * scale;
        let (width, height) = (size.x.round() as usize, size.y.round() as usize);
        if width == 0 || height == 0 {
            return Err("a frame without a size".into());
        }
        let mut out = vec![0; width * height * 4];
        let part = ctx.data(|data| data.get_temp(Id::new("painted part"))).unwrap_or(Rect::EVERYTHING);
        for ClippedPrimitive { clip_rect, primitive } in ctx.tessellate(output.shapes.clone(), scale) {
            let clip_rect = clip_rect.intersect(part);
            let Primitive::Mesh(mesh) = primitive else { continue };
            let Some(texture) = self.textures.get(&mesh.texture_id) else { continue };
            let pixel = |point: f32, end: usize| ((point * scale).round().max(0.0) as usize).min(end);
            let clip = [
                pixel(clip_rect.min.x, width), pixel(clip_rect.min.y, height),
                pixel(clip_rect.max.x, width), pixel(clip_rect.max.y, height),
            ];
            paint(&mut out, width, clip, &mesh, texture, scale);
        }
        image::RgbaImage::from_raw(width as u32, height as u32, out).ok_or_else(|| "a frame without a size".into())
    }
}

fn paint(out: &mut [u8], stride: usize, clip: [usize; 4], mesh: &Mesh, texture: &Texture, scale: f32) {
    let edge = |a: [i64; 2], b: [i64; 2], c: [i64; 2]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let place = |v: f32| (f64::from(v * scale) * SUBPIXELS as f64).round() as i64;
    for triangle in mesh.indices.as_chunks::<3>().0 {
        let mut corners = [0, 1, 2].map(|i| &mesh.vertices[triangle[i] as usize]);
        let mut at = corners.map(|v| [place(v.pos.x), place(v.pos.y)]);
        let mut area = edge(at[0], at[1], at[2]);
        if area == 0 {
            continue;
        }
        if area < 0 {
            at.swap(1, 2);
            corners.swap(1, 2);
            area = -area;
        }
        let bounds = |axis: usize, start: usize, end: usize| {
            let [a, b, c] = at.map(|p| p[axis]);
            let first = a.min(b).min(c).div_euclid(SUBPIXELS).max(start as i64) as usize;
            let last = (a.max(b).max(c).div_euclid(SUBPIXELS) + 1).max(0) as usize;
            (first, last.min(end))
        };
        let ((left, right), (top, bottom)) = (bounds(0, clip[0], clip[2]), bounds(1, clip[1], clip[3]));
        if left >= right || top >= bottom {
            continue;
        }
        // A pixel centre on an edge two triangles share belongs to one of them.
        let sides = [(at[1], at[2]), (at[2], at[0]), (at[0], at[1])];
        let least = sides.map(|(a, b)| i64::from(!((a[1] == b[1] && b[0] > a[0]) || b[1] < a[1])));
        let step = sides.map(|(a, b)| -(b[1] - a[1]) * SUBPIXELS);
        let colour = corners.map(|v| v.color.to_array().map(f32::from));
        let uv = corners.map(|v| [v.uv.x * texture.width as f32 - 0.5, v.uv.y * texture.height as f32 - 0.5]);
        // Most of a frame is flat colour, which needs no arithmetic per pixel.
        let flat = (colour.iter().all(|c| *c == colour[0]) && uv.iter().all(|p| *p == uv[0]))
            .then(|| blend_source(colour[0], texture.sample(uv[0][0], uv[0][1])));
        for y in top..bottom {
            let centre = [left as i64 * SUBPIXELS + SUBPIXELS / 2, y as i64 * SUBPIXELS + SUBPIXELS / 2];
            let start = sides.map(|(a, b)| edge(a, b, centre));
            let Some((first, last)) = span(start, step, least, right - left) else { continue };
            let row = &mut out[(y * stride + left + first) * 4..][..(last - first) * 4];
            if let Some(source) = flat {
                fill(row, source);
                continue;
            }
            for (x, pixel) in (first..last).zip(row.as_chunks_mut::<4>().0) {
                let weight: [f32; 3] = std::array::from_fn(|k| (start[k] + x as i64 * step[k]) as f32 / area as f32);
                let mix = |values: [f32; 3]| weight[0] * values[0] + weight[1] * values[1] + weight[2] * values[2];
                let texel = texture.sample(mix(uv.map(|p| p[0])), mix(uv.map(|p| p[1])));
                blend(pixel, blend_source(std::array::from_fn(|k| mix(colour.map(|c| c[k]))), texel));
            }
        }
    }
}

/// The first and one past the last pixel of a row that lie inside all three
/// sides. A triangle is convex, so there is only one such run.
fn span(start: [i64; 3], step: [i64; 3], least: [i64; 3], width: usize) -> Option<(usize, usize)> {
    let (mut first, mut last) = (0, width as i64);
    for k in 0..3 {
        // start + x * step >= least
        let short = least[k] - start[k];
        match step[k].signum() {
            1 => first = first.max(short.div_euclid(step[k]) + i64::from(short.rem_euclid(step[k]) != 0)),
            -1 => last = last.min((-short).div_euclid(-step[k]) + 1),
            _ if short > 0 => return None,
            _ => {}
        }
    }
    (first < last).then_some((first as usize, last as usize))
}

fn blend_source(colour: [f32; 4], texel: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|k| colour[k] * texel[k] / 255.0)
}

fn blend(pixel: &mut [u8; 4], source: [f32; 4]) {
    let keep = 1.0 - source[3] / 255.0;
    for (below, above) in pixel.iter_mut().zip(source) {
        *below = (above + f32::from(*below) * keep + 0.5).clamp(0.0, 255.0) as u8;
    }
}

fn fill(row: &mut [u8], source: [f32; 4]) {
    if source[3] >= 255.0 {
        let mut colour = [0; 4];
        blend(&mut colour, source);
        let whole = colour.repeat(row.len() / 4);
        row.copy_from_slice(&whole);
    } else if source.iter().any(|value| *value > 0.0) {
        for pixel in row.as_chunks_mut::<4>().0 {
            blend(pixel, source);
        }
    }
}

impl Texture {
    fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        let (column, row) = (u.floor(), v.floor());
        let (right, down) = (u - column, v - row);
        let at = |x: f32, y: f32| {
            self.pixels[(y.max(0.0) as usize).min(self.height - 1) * self.width + (x.max(0.0) as usize).min(self.width - 1)]
        };
        let corners = [at(column, row), at(column + 1.0, row), at(column, row + 1.0), at(column + 1.0, row + 1.0)];
        std::array::from_fn(|k| {
            let [a, b, c, d] = corners.map(|texel| texel[k]);
            let above = a + (b - a) * right;
            above + (c + (d - c) * right - above) * down
        })
    }
}
