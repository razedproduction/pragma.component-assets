//! Vectors in `f64`, checked access and the distance to a triangle.
//!
//! Only `+ - * /` and `sqrt` are used in this crate. IEEE 754 fixes their results to the bit, and
//! Rust neither reorders nor fuses them, so levels are equal on every platform. No `powf`, `sin`,
//! `mul_add` and the like: those come from the platform's library.

pub(crate) type V3 = [f64; 3];

/// "No element" in the linked lists.
pub(crate) const NONE: u32 = u32::MAX;

/// The element, or the default. All indices of this crate are in range by construction; a defect
/// gives a poor level instead of a panic.
#[inline]
pub(crate) fn at<T: Copy + Default>(slice: &[T], i: u32) -> T {
    debug_assert!((i as usize) < slice.len());
    slice.get(i as usize).copied().unwrap_or_default()
}

#[inline]
pub(crate) fn put<T>(slice: &mut [T], i: u32, value: T) {
    debug_assert!((i as usize) < slice.len());
    if let Some(slot) = slice.get_mut(i as usize) {
        *slot = value;
    }
}

/// Row `i` of a table with rows of `stride`.
#[inline]
pub(crate) fn row<T>(table: &[T], stride: usize, i: u32) -> &[T] {
    let start = (i as usize).saturating_mul(stride);
    table
        .get(start..start.saturating_add(stride))
        .unwrap_or_default()
}

#[inline]
pub(crate) fn row_mut<T>(table: &mut [T], stride: usize, i: u32) -> &mut [T] {
    let start = (i as usize).saturating_mul(stride);
    table
        .get_mut(start..start.saturating_add(stride))
        .unwrap_or_default()
}

/// The length as an index; input sizes are checked to fit.
pub(crate) fn index(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(NONE)
}

#[inline]
pub(crate) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
pub(crate) fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
pub(crate) fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

#[inline]
pub(crate) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
pub(crate) fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Of unit length, or zero if it has none.
pub(crate) fn unit(a: V3) -> V3 {
    let length = dot(a, a).sqrt();
    if length > 0.0 {
        scale(a, 1.0 / length)
    } else {
        [0.0; 3]
    }
}

/// Twice the area, along the normal.
#[inline]
pub(crate) fn normal(t: [V3; 3]) -> V3 {
    cross(sub(t[1], t[0]), sub(t[2], t[0]))
}

fn segment_distance2(p: V3, a: V3, b: V3) -> f64 {
    let (ab, ap) = (sub(b, a), sub(p, a));
    let length2 = dot(ab, ab);
    let t = if length2 > 0.0 {
        (dot(ap, ab) / length2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let d = sub(ap, scale(ab, t));
    dot(d, d)
}

/// A triangle prepared for many distances.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Flat {
    corners: [V3; 3],
    normal: V3,
    /// 1 over the squared length of the normal, or 0 without an area.
    inverse: f64,
    /// Inward from each edge, in the plane.
    inward: [V3; 3],
}

impl Flat {
    pub(crate) fn new(corners: [V3; 3]) -> Self {
        let normal = normal(corners);
        let length2 = dot(normal, normal);
        let [a, b, c] = corners;
        Self {
            corners,
            normal,
            inverse: if length2 > 0.0 { 1.0 / length2 } else { 0.0 },
            inward: [sub(b, a), sub(c, b), sub(a, c)].map(|edge| cross(normal, edge)),
        }
    }

    /// The square of the distance from a point, if that is less than `best`: to the plane if the
    /// point is above the inside, otherwise to the nearest edge.
    pub(crate) fn nearer(&self, p: V3, best: f64) -> Option<f64> {
        let [a, b, c] = self.corners;
        let height = dot(sub(p, a), self.normal);
        let plane = height * height * self.inverse;
        if plane >= best {
            return None;
        }
        let [ab, bc, ca] = self.inward;
        let sides = [dot(ab, sub(p, a)), dot(bc, sub(p, b)), dot(ca, sub(p, c))];
        let flat = self.inverse > 0.0;
        if flat && sides.iter().all(|side| *side >= 0.0) {
            return Some(plane);
        }
        let mut least = best;
        for (side, from, to) in [(sides[0], a, b), (sides[1], b, c), (sides[2], c, a)] {
            // The nearest edge is one that the point is outside of.
            if side <= 0.0 || !flat {
                least = least.min(segment_distance2(p, from, to));
            }
        }
        (least < best).then_some(least)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn point() -> impl Strategy<Value = V3> {
        prop::array::uniform3(-1.0..1.0f64)
    }

    proptest! {
        /// Against the best of many points of the triangle.
        #[test]
        fn distance_to_a_triangle(p in point(), t in prop::array::uniform3(point())) {
            let exact = Flat::new(t).nearer(p, f64::INFINITY).unwrap().sqrt();
            let mut sampled = f64::INFINITY;
            for i in 0..=60 {
                for j in 0..=60i32.saturating_sub(i) {
                    let (u, v) = (f64::from(i) / 60.0, f64::from(j) / 60.0);
                    let q = add(add(scale(t[0], 1.0 - u - v), scale(t[1], u)), scale(t[2], v));
                    let d = sub(p, q);
                    sampled = sampled.min(dot(d, d).sqrt());
                }
            }
            prop_assert!(exact <= sampled + 1e-9 && sampled <= exact + 0.06, "{exact} {sampled}");
        }
    }
}
