//! From the error of a level to the size on screen at which it may be drawn.

/// No size is larger than this, also for a level without error.
const LARGEST: f64 = 1_048_576.0;

/// For each level, from fine to coarse, the diameter in pixels of the object's bounding sphere
/// under which the level differs from the original by less than `pixels`.
///
/// `errors` are the levels' [`error`](crate::Level::error)s and `radius` that of the bounding
/// sphere, both in the units of the mesh. An object whose sphere is `d` pixels across shows
/// `d / (2 * radius)` pixels for each unit, so an error `e` is `e * d / (2 * radius)` pixels, and
///
/// ```text
/// size = 2 * radius * pixels / error
/// ```
///
/// One pixel is a good default for `pixels`. The sizes are finite, positive, at most 2^20 and
/// strictly decreasing: a level whose error is not above that of the one before gets the next
/// smaller number. Parts of one mesh that are drawn as objects of their own each pass their own
/// radius with the shared errors, and so change levels at the same distance.
///
/// A renderer that keeps a coarse level until the object is some factor larger than its size, to
/// avoid flicker, exceeds `pixels` by that factor; divide `pixels` by it to be strict. The
/// formula holds for objects scaled alike in all directions.
///
/// `None` if `radius` or `pixels` is not finite and positive, or an error is negative or NaN.
///
/// ```
/// use pragma_assets_mesh::lod_sizes;
///
/// // One unit is 100 pixels when a sphere of radius 1 is 200 pixels across.
/// assert_eq!(lod_sizes(&[0.01, 0.04], 1.0, 1.0), Some(vec![200.0, 50.0]));
/// let equal = lod_sizes(&[0.01, 0.01], 1.0, 1.0).ok_or("no size")?;
/// assert!(equal[1] < equal[0]);
/// assert_eq!(lod_sizes(&[0.01], 0.0, 1.0), None);
/// # Ok::<(), &str>(())
/// ```
pub fn lod_sizes(errors: &[f32], radius: f32, pixels: f32) -> Option<Vec<f32>> {
    let positive = |x: f32| x.is_finite() && x > 0.0;
    if !positive(radius) || !positive(pixels) || errors.iter().any(|e| e.is_nan() || *e < 0.0) {
        return None;
    }
    let across = 2.0 * f64::from(radius) * f64::from(pixels);
    let mut before = f32::INFINITY;
    let size = |error: &f32| {
        // A division by zero is infinite and gets the largest size. The smallest leaves room to
        // count down from.
        let size = (across / f64::from(*error)).clamp(f64::from(f32::MIN_POSITIVE), LARGEST) as f32;
        before = size.min(before.next_down());
        before
    };
    Some(errors.iter().map(size).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strictly_decreasing_and_positive() {
        let errors = [0.0, 0.0, 1e-30, 0.5, 0.5, f32::MAX, f32::MAX, f32::INFINITY];
        for (radius, pixels) in [(1.0, 1.0), (f32::MAX, 1.0), (f32::MIN_POSITIVE, 0.5)] {
            let sizes = lod_sizes(&errors, radius, pixels).unwrap();
            assert!(sizes.windows(2).all(|p| p[1] < p[0]), "{sizes:?}");
            assert!(sizes.iter().all(|s| s.is_finite() && *s > 0.0), "{sizes:?}");
        }
    }

    #[test]
    fn refuses_nonsense() {
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(lod_sizes(&[0.1], bad, 1.0), None);
            assert_eq!(lod_sizes(&[0.1], 1.0, bad), None);
        }
        assert_eq!(lod_sizes(&[-0.1], 1.0, 1.0), None);
        assert_eq!(lod_sizes(&[f32::NAN], 1.0, 1.0), None);
        assert_eq!(lod_sizes(&[], 1.0, 1.0), Some(vec![]));
    }
}
