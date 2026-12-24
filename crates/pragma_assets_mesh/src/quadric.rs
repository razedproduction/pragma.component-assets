//! The generalized quadric of Garland and Heckbert, "Simplifying Surfaces with Color and Texture
//! using Quadric Error Metrics" (1998): the squared distance to the plane of a triangle in the
//! space of position and attributes together.
//!
//! For `m` dimensions a quadric is a slice of [`stride`] numbers: the upper half of the symmetric
//! `A` by rows, then `b`, then `c`, then the sum of the weights. The error of `x` is
//! `x A x + 2 b x + c`.

use crate::math::{V3, dot, scale};

/// Position 3, normal 3, texture coordinates 2, color 4, skin 4.
pub(crate) const MAX_DIM: usize = 16;

/// A point in the space of position and attributes; only the first `m` numbers count.
pub(crate) type Point = [f64; MAX_DIM];

/// Numbers of a quadric in `m` dimensions.
pub(crate) const fn stride(m: usize) -> usize {
    let half = m.saturating_mul(m.saturating_add(1)).div_euclid(2);
    half.saturating_add(m).saturating_add(2)
}

/// Adds `other` to `into`.
pub(crate) fn merge(into: &mut [f64], other: &[f64]) {
    for (a, b) in into.iter_mut().zip(other) {
        *a += b;
    }
}

/// The sum of the weights.
pub(crate) fn weight(q: &[f64]) -> f64 {
    q.last().copied().unwrap_or_default()
}

/// The weighted sum of squared distances of `x`, not below zero.
pub(crate) fn error(q: &[f64], m: usize, x: &Point) -> f64 {
    let mut rest = q;
    let mut sum = 0.0;
    let mut tail = x.get(..m).unwrap_or_default();
    while let Some((&xi, after)) = tail.split_first() {
        let Some((row, next)) = rest.split_at_checked(tail.len()) else {
            break;
        };
        if let Some((&diagonal, others)) = row.split_first() {
            let mut across = 0.0;
            for (a, xj) in others.iter().zip(after) {
                across += a * xj;
            }
            sum += xi * (diagonal * xi + 2.0 * across);
        }
        (rest, tail) = (next, after);
    }
    for (b, xi) in rest.iter().zip(x.iter().take(m)) {
        sum += 2.0 * b * xi;
    }
    (sum + rest.get(m).copied().unwrap_or_default()).max(0.0)
}

fn dot_m(a: &Point, b: &Point) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// `a + b * s`
fn along(a: &Point, b: &Point, s: f64) -> Point {
    let mut out = *a;
    for (o, b) in out.iter_mut().zip(b) {
        *o += b * s;
    }
    out
}

/// The quadric of the plane through three points, times `w`, added to `q`. Dimensions from `m`
/// on must be zero. Points on one line give the distance to that line.
pub(crate) fn add_triangle(q: &mut [f64], m: usize, points: [&Point; 3], w: f64) {
    let [p, a, b] = points;
    let direction = |v: Point| {
        let length = dot_m(&v, &v).sqrt();
        if length > 0.0 {
            along(&[0.0; MAX_DIM], &v, 1.0 / length)
        } else {
            [0.0; MAX_DIM]
        }
    };
    let e1 = direction(along(a, p, -1.0));
    let side = along(b, p, -1.0);
    let e2 = direction(along(&side, &e1, -dot_m(&side, &e1)));
    let (p1, p2) = (dot_m(p, &e1), dot_m(p, &e2));
    let mut out = q.iter_mut();
    for (i, (x1, x2)) in e1.iter().zip(&e2).enumerate().take(m) {
        for (j, (y1, y2)) in e1.iter().zip(&e2).enumerate().take(m).skip(i) {
            let identity = if i == j { 1.0 } else { 0.0 };
            if let Some(o) = out.next() {
                *o += w * (identity - x1 * y1 - x2 * y2);
            }
        }
    }
    for ((x1, x2), x) in e1.iter().zip(&e2).zip(p).take(m) {
        if let Some(o) = out.next() {
            *o += w * (p1 * x1 + p2 * x2 - x);
        }
    }
    for value in [dot_m(p, p) - p1 * p1 - p2 * p2, 1.0] {
        if let Some(o) = out.next() {
            *o += w * value;
        }
    }
}

/// The quadric of the plane through `p` with the unit normal `n`, for positions only, times `w`,
/// added to `q`.
pub(crate) fn add_plane(q: &mut [f64], m: usize, n: V3, p: V3, w: f64) {
    let d = -dot(n, p);
    let nd = scale(n, d);
    let mut out = q.iter_mut();
    for i in 0..m {
        for j in i..m {
            if let (Some(o), Some(x), Some(y)) = (out.next(), n.get(i), n.get(j)) {
                *o += w * x * y;
            }
        }
    }
    for i in 0..m {
        if let (Some(o), Some(x)) = (out.next(), nd.get(i)) {
            *o += w * x;
        }
    }
    for value in [d * d, 1.0] {
        if let Some(o) = out.next() {
            *o += w * value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(values: &[f64]) -> Point {
        let mut out = [0.0; MAX_DIM];
        out[..values.len()].copy_from_slice(values);
        out
    }

    #[test]
    fn distance_in_five_dimensions() {
        let m = 5;
        let (p, a, b) = (
            point(&[0.0, 0.0, 0.0, 1.0, 0.0]),
            point(&[1.0, 0.0, 0.0, 1.0, 1.0]),
            point(&[0.0, 1.0, 0.0, 1.0, 0.0]),
        );
        let mut q = vec![0.0; stride(m)];
        add_triangle(&mut q, m, [&p, &a, &b], 2.0);
        assert_eq!(weight(&q), 2.0);
        for on in [p, a, b, point(&[0.5, 0.25, 0.0, 1.0, 0.5])] {
            assert!(error(&q, m, &on) < 1e-12);
        }
        // Three above the plane and four off in an attribute that is constant on it.
        let off = point(&[0.5, 0.25, 3.0, 5.0, 0.5]);
        assert!((error(&q, m, &off) - 2.0 * 25.0).abs() < 1e-9);
    }

    #[test]
    fn plane_ignores_attributes() {
        let m = 8;
        let mut q = vec![0.0; stride(m)];
        add_plane(&mut q, m, [0.0, 0.6, 0.8], [0.0, 0.0, 1.0], 3.0);
        let x = point(&[7.0, 0.0, 3.0, 9.0, 9.0, 9.0, 9.0, 9.0]);
        assert!((error(&q, m, &x) - 3.0 * 1.6 * 1.6).abs() < 1e-9);
    }
}
