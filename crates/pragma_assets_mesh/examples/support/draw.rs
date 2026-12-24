//! A small rasterizer: parallel projection, one light, a checkered texture, 4 by 4 samples.
use crate::models::Vec3;
use pragma_assets_mesh::Part;
use std::{error::Error, fs::File, io::BufWriter, path::Path};

const SAMPLES: usize = 4;

#[derive(Clone)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[u8; 3]>,
}

impl Picture {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![[38, 40, 46]; width * height],
        }
    }

    pub fn paste(&mut self, other: &Self, x: usize, y: usize, zoom: usize) {
        for j in 0..other.height * zoom {
            for i in 0..other.width * zoom {
                let (tx, ty) = (x + i, y + j);
                if tx < self.width && ty < self.height {
                    self.pixels[ty * self.width + tx] =
                        other.pixels[j / zoom * other.width + i / zoom];
                }
            }
        }
    }

    /// The difference times `gain`, its mean over the pixels that either draws, and its maximum,
    /// both of the strongest channel from 0 to 255.
    pub fn difference(&self, other: &Self, gain: u8) -> (Self, f32, u8) {
        let mut out = Self::new(self.width, self.height);
        let background = out.pixels[0];
        let (mut sum, mut count, mut max) = (0.0, 0, 0);
        for ((o, a), b) in out.pixels.iter_mut().zip(&self.pixels).zip(&other.pixels) {
            let d = [0, 1, 2].map(|i| a[i].abs_diff(b[i]));
            *o = d.map(|d| d.saturating_mul(gain));
            if *a != background || *b != background {
                let most = d.into_iter().max().unwrap_or(0);
                sum += f32::from(most);
                count += 1;
                max = max.max(most);
            }
        }
        (out, sum / count.max(1) as f32, max)
    }

    pub fn save(&self, path: &Path) -> Result<(), Box<dyn Error>> {
        let file = BufWriter::new(File::create(path)?);
        let mut encoder = png::Encoder::new(
            file,
            u32::try_from(self.width)?,
            u32::try_from(self.height)?,
        );
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(self.pixels.as_flattened())?;
        Ok(())
    }
}

/// Where the camera is: the same for the original and all of its levels.
pub struct View {
    middle: Vec3,
    radius: f32,
    axes: [Vec3; 3],
}

impl View {
    pub fn new(parts: &[Part], radius: f32) -> Self {
        let mut lo = Vec3::new(f32::MAX, f32::MAX, f32::MAX);
        let mut hi = -lo;
        for p in parts.iter().flat_map(|p| &p.positions) {
            lo = Vec3::new(lo.x.min(p[0]), lo.y.min(p[1]), lo.z.min(p[2]));
            hi = Vec3::new(hi.x.max(p[0]), hi.y.max(p[1]), hi.z.max(p[2]));
        }
        let back = Vec3::new(0.45, 0.45, 1.0).normalize();
        let right = Vec3::new(0.0, 1.0, 0.0).cross(back).normalize();
        Self {
            middle: (lo + hi) * 0.5,
            radius,
            axes: [right, back.cross(right), back],
        }
    }

    /// A square of `side` pixels in which the bounding sphere is `across` pixels wide.
    pub fn draw(&self, parts: &[Part], side: usize, across: f32, edges: bool) -> Picture {
        let fine = side * SAMPLES;
        let scale = across * SAMPLES as f32 / (2.0 * self.radius);
        let mut depth = vec![f32::NEG_INFINITY; fine * fine];
        let mut color = vec![[38.0f32, 40.0, 46.0]; fine * fine];
        for (number, part) in parts.iter().enumerate() {
            for t in part.indices.as_chunks::<3>().0 {
                let t = t.map(|i| i as usize);
                let place = t.map(|i| {
                    let p = Vec3::from_array(part.positions[i]) - self.middle;
                    let half = fine as f32 * 0.5;
                    [
                        half + p.dot(self.axes[0]) * scale,
                        half - p.dot(self.axes[1]) * scale,
                        p.dot(self.axes[2]) * scale,
                    ]
                });
                let [a, b, c] = place;
                let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                if area == 0.0 {
                    continue;
                }
                let range = |i: usize| {
                    let lo = a[i].min(b[i]).min(c[i]).max(0.0) as usize;
                    let hi = a[i].max(b[i]).max(c[i]).max(0.0) as usize + 1;
                    lo..hi.min(fine)
                };
                for y in range(1) {
                    for x in range(0) {
                        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                        let side = |p: [f32; 3], q: [f32; 3]| {
                            ((q[0] - p[0]) * (py - p[1]) - (q[1] - p[1]) * (px - p[0])) / area
                        };
                        let w = [side(b, c), side(c, a), side(a, b)];
                        if w.iter().any(|w| *w < 0.0) {
                            continue;
                        }
                        let z = w[0] * a[2] + w[1] * b[2] + w[2] * c[2];
                        let i = y * fine + x;
                        if z <= depth[i] {
                            continue;
                        }
                        depth[i] = z;
                        let mut shade = self.shade(part, number, t, w, area < 0.0);
                        // Thin lines along the edges, by the distance to them in pixels.
                        let near = |k: usize| {
                            let (p, q) = (place[(k + 1) % 3], place[(k + 2) % 3]);
                            let length = (q[0] - p[0]).hypot(q[1] - p[1]);
                            w[k] * area.abs() / length < 1.6
                        };
                        if edges && (0..3).any(near) {
                            shade = shade.map(|s| s * 0.35);
                        }
                        color[i] = shade;
                    }
                }
            }
        }
        let mut out = Picture::new(side, side);
        for (i, pixel) in out.pixels.iter_mut().enumerate() {
            let (x, y) = (i % side * SAMPLES, i / side * SAMPLES);
            let mut sum = [0.0; 3];
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let c = color[(y + sy) * fine + x + sx];
                    sum = [0, 1, 2].map(|k| sum[k] + c[k]);
                }
            }
            *pixel = sum.map(|s| (s / (SAMPLES * SAMPLES) as f32).clamp(0.0, 255.0) as u8);
        }
        out
    }

    /// Front faces come out clockwise with y down. Back faces are red: they should not be seen
    /// on a closed model.
    fn shade(
        &self,
        part: &Part,
        number: usize,
        t: [usize; 3],
        w: [f32; 3],
        front: bool,
    ) -> [f32; 3] {
        fn mix<const N: usize>(
            values: &[[f32; N]],
            t: [usize; 3],
            w: [f32; 3],
        ) -> Option<[f32; N]> {
            let get = |i: usize| values.get(i);
            let (a, b, c) = (get(t[0])?, get(t[1])?, get(t[2])?);
            Some(std::array::from_fn(|i| {
                a[i] * w[0] + b[i] * w[1] + c[i] * w[2]
            }))
        }
        let base = match (mix(&part.colors, t, w), mix(&part.uv, t, w)) {
            (Some([r, g, b, _]), _) => [r, g, b].map(|x| x.sqrt() * 255.0),
            (None, Some([u, v])) => {
                let dark = ((u * 12.0).floor() + (v * 12.0).floor()).rem_euclid(2.0) > 0.5;
                match (number, dark) {
                    (0, false) => [225.0, 215.0, 200.0],
                    (0, true) => [150.0, 165.0, 190.0],
                    (_, false) => [235.0, 170.0, 90.0],
                    (_, true) => [180.0, 110.0, 60.0],
                }
            }
            (None, None) => [200.0; 3],
        };
        let n = mix(&part.normals, t, w).map_or(self.axes[2], |n| Vec3::from_array(n).normalize());
        let light = (self.axes[0] * -0.5 + self.axes[1] * 0.6 + self.axes[2] * 0.7).normalize();
        let half = (light + self.axes[2]).normalize();
        let lit = 0.25 + 0.75 * n.dot(light).max(0.0);
        let shine = n.dot(half).max(0.0).powi(40) * 70.0;
        if front {
            base.map(|x| x * lit + shine)
        } else {
            [200.0, 30.0, 30.0]
        }
    }
}
