//! Models made by a formula, each for one thing that simplification may break.
use super::Vec3;
use pragma_assets_mesh::Part;
use std::f32::consts::{PI, TAU};

/// Adds a grid of `across` by `down` squares, each corner by `at(u, v)` with both from 0 to 1.
/// Seen from outside, `u` goes right and `v` up.
fn grid(part: &mut Part, across: u32, down: u32, mut at: impl FnMut(&mut Part, f32, f32)) {
    let first = part.positions.len() as u32;
    for j in 0..=down {
        for i in 0..=across {
            at(part, i as f32 / across as f32, j as f32 / down as f32);
        }
    }
    for j in 0..down {
        for i in 0..across {
            let a = first + j * (across + 1) + i;
            let (b, c, d) = (a + 1, a + across + 1, a + across + 2);
            part.indices.extend([a, b, d, a, d, c]);
        }
    }
}

/// Exactly periodic, so that both sides of a seam are the same place.
fn turn(u: f32) -> (f32, f32) {
    let a = if u >= 1.0 { 0.0 } else { u * TAU };
    (a.cos(), a.sin())
}

fn sphere_point(u: f32, v: f32) -> Vec3 {
    let (cos, sin) = turn(u);
    let ring = if v <= 0.0 || v >= 1.0 {
        0.0
    } else {
        (v * PI).sin()
    };
    Vec3::new(ring * cos, -(v * PI).cos(), -ring * sin)
}

/// A closed sphere with a texture that has a seam and two poles, smooth normals and tangents.
pub fn globe(across: u32) -> Part {
    let mut part = Part::default();
    grid(&mut part, across, across / 2, |part, u, v| {
        let p = sphere_point(u, v);
        let (cos, sin) = turn(u);
        part.positions.push(p.to_array());
        part.normals.push(p.to_array());
        part.uv.push([u, 1.0 - v]);
        part.tangents.push([-sin, 0.0, -cos, 1.0]);
    });
    part
}

/// The globe cut into two materials along a zigzag line.
pub fn two_materials(across: u32) -> Vec<Part> {
    let whole = globe(across);
    let mut parts = [Part::default(), Part::default()];
    for (i, triangle) in whole.indices.as_chunks::<3>().0.iter().enumerate() {
        let square = i as u32 / 2;
        let (x, y) = (square % across, square / across);
        let edge = across / 4 + (x % 16).abs_diff(8) / 2;
        let part = &mut parts[usize::from(y >= edge)];
        for &v in triangle {
            part.indices.push(part.positions.len() as u32);
            let v = v as usize;
            part.positions.push(whole.positions[v]);
            part.normals.push(whole.normals[v]);
            part.uv.push(whole.uv[v]);
        }
    }
    parts.into()
}

/// A box of 2 by 2 by 2 with a panel sunk into each side: hard edges everywhere, and each side has
/// the whole texture.
pub fn rounded_crate(squares: u32) -> Part {
    let mut part = Part::default();
    let sides = [
        (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
        (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
        (Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 1.0, 0.0)),
        (Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 1.0, 0.0)),
        (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, -1.0)),
        (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)),
    ];
    let n = squares as i32;
    let sunk = |i: i32, j: i32| i > n / 4 && j > n / 4 && i < n - n / 4 && j < n - n / 4;
    for (right, up) in sides {
        let out = right.cross(up);
        // Every square has its own corners and normal; equal ones are joined by the simplifier.
        for j in 0..n {
            for i in 0..n {
                let corners = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
                let at = |(i, j): (i32, i32)| {
                    let (x, y) = (
                        i as f32 / n as f32 * 2.0 - 1.0,
                        j as f32 / n as f32 * 2.0 - 1.0,
                    );
                    let depth = if sunk(i, j) { 0.85 } else { 1.0 };
                    right * x + up * y + out * depth
                };
                let p = corners.map(at);
                for t in [[0, 1, 2], [0, 2, 3]] {
                    let n = (p[t[1]] - p[t[0]]).cross(p[t[2]] - p[t[0]]).normalize();
                    for c in t {
                        part.indices.push(part.positions.len() as u32);
                        part.positions.push(p[c].to_array());
                        part.normals.push(n.to_array());
                        let (i, j) = corners[c];
                        part.uv
                            .push([i as f32 / squares as f32, 1.0 - j as f32 / squares as f32]);
                    }
                }
            }
        }
    }
    part
}

/// A closed arm along x with a bulge, a texture seam and three joints whose weights blend.
pub fn arm(around: u32, along: u32) -> Part {
    let mut part = Part::default();
    grid(&mut part, around, along, |part, u, v| {
        let (cos, sin) = turn(u);
        let x = v * 6.0 - 3.0;
        let profile = |v: f32| {
            if v <= 0.0 || v >= 1.0 {
                0.0
            } else {
                (0.5 + 0.15 * (v * TAU * 2.0).sin()) * (1.0 - (2.0 * v - 1.0).powi(8)).sqrt()
            }
        };
        let r = profile(v);
        part.positions.push([x, r * cos, r * sin]);
        let slope = (profile((v + 0.001).min(0.9999)) - profile((v - 0.001).max(0.0001))) / 0.012;
        let n = Vec3::new(-slope, cos, sin).normalize();
        part.normals.push(n.to_array());
        part.uv.push([u, v]);
        part.tangents.push([0.0, -sin, cos, 1.0]);
        // Joints around x = -2, 0 and 2, each blending into the next over one unit.
        let first = (x + 1.5).clamp(0.0, 1.0);
        let second = (x - 0.5).clamp(0.0, 1.0);
        part.joints.push([0, 1, 2, 0]);
        part.weights
            .push([1.0 - first, first - second, second, 0.0]);
    });
    part
}

/// An open sheet with hills and a path painted on in vertex colors.
pub fn terrain(squares: u32) -> Part {
    let mut part = Part::default();
    let height = |x: f32, z: f32| 0.25 * (x * 2.1).sin() * (z * 1.7).cos() + 0.05 * (x * 7.0).sin();
    grid(&mut part, squares, squares, |part, u, v| {
        let (x, z) = (u * 4.0 - 2.0, 2.0 - v * 4.0);
        part.positions.push([x, height(x, z), z]);
        let e = 0.01;
        let n = Vec3::new(
            height(x - e, z) - height(x + e, z),
            2.0 * e,
            height(x, z - e) - height(x, z + e),
        );
        part.normals.push(n.normalize().to_array());
        let path = (z - 0.6 * (x * 1.5).sin()).abs() < 0.25;
        part.colors.push(if path {
            [0.55, 0.4, 0.2, 1.0]
        } else {
            [0.15, 0.45, 0.12, 1.0]
        });
    });
    part
}
