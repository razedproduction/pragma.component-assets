//! Models to simplify: the Utah teapot, Suzanne and generated ones.
// Fixed tables and small grids.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::panic
)]
pub mod generated;
pub mod measure;
pub mod teapot;

use pragma_assets_mesh::Part;
use std::ops::{Add, Mul, Neg, Sub};

/// As much of a vector as the models need.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);

    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
    pub fn from_array([x, y, z]: [f32; 3]) -> Self {
        Self::new(x, y, z)
    }
    pub fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
    pub fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn cross(self, o: Self) -> Self {
        Self::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }
    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }
    pub fn distance(self, o: Self) -> f32 {
        (self - o).length()
    }
    pub fn normalize(self) -> Self {
        self * (1.0 / self.length())
    }
}

impl Add for Vec3 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for Vec3 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f32> for Vec3 {
    type Output = Self;
    fn mul(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }
}
impl Neg for Vec3 {
    type Output = Self;
    fn neg(self) -> Self {
        self * -1.0
    }
}

/// Suzanne: about 2.7 wide and 1.9 high around the origin, y up, facing +z.
pub fn suzanne() -> Part {
    let data = include_bytes!("suzanne.bin");
    let (words, _) = data.as_chunks::<4>();
    let count = |i: usize| u32::from_le_bytes(words[i]) as usize;
    let (vertices, indices) = (count(0), count(1));
    let end = 2 + vertices * 8;
    let mut part = Part::default();
    for vertex in words[2..end].as_chunks::<8>().0 {
        let [x, y, z, nx, ny, nz, u, v] = vertex.map(f32::from_le_bytes);
        part.positions.push([x, y, z]);
        part.normals.push([nx, ny, nz]);
        part.uv.push([u, v]);
    }
    let list = &data[end * 4..end * 4 + indices * 2];
    let list = list.as_chunks::<2>().0.iter();
    part.indices = list.map(|i| u32::from(u16::from_le_bytes(*i))).collect();
    part
}

/// All models by name.
pub fn all() -> Vec<(&'static str, Vec<Part>)> {
    vec![
        ("teapot", vec![teapot::teapot(12)]),
        ("suzanne", vec![suzanne()]),
        ("globe", vec![generated::globe(96)]),
        ("crate", vec![generated::rounded_crate(16)]),
        ("arm", vec![generated::arm(48, 120)]),
        ("ball", generated::two_materials(96)),
        ("terrain", vec![generated::terrain(64)]),
    ]
}
