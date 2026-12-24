//! The chain of levels: how far to go, and what each level looks like as data.

use crate::collapse::{End, Simplifier, working_bytes};
use crate::math::{NONE, at, index, put};
use crate::surface::{Wedge, validate, weld, weld_bytes};
use crate::{Level, LodChain, LodSettings, MeshError, MeshLimits, Part, PartRef, Stop};

/// A level with more than this share of the triangles of the one before is not worth its memory.
const LITTLE_GAIN: f64 = 0.8;

/// Coarser and coarser versions of `parts`, simplified together as one surface.
///
/// Each level aims at [`LodSettings::ratio`] of the triangles of the level before. The chain ends
/// at [`LodSettings::levels`], at [`LodSettings::max_error`], where the shape allows no more, or
/// at a limit; [`LodChain::stop`] tells which. A mesh that cannot be simplified gives a chain
/// without levels. Every level has fewer triangles than the one before.
///
/// `cancelled` is asked every few dozen milliseconds and ends the call, except while the input is
/// prepared, which takes up to about a second for a million triangles.
///
/// # Errors
///
/// [`MeshError`] for settings out of range, input that is no valid mesh or is over the limits,
/// and [`MeshError::Cancelled`].
///
/// ```
/// use pragma_assets_mesh::{LodSettings, MeshLimits, PartRef, Stop, build_lods};
///
/// // A tetrahedron has nothing to give.
/// let part = PartRef {
///     positions: &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
///     indices: &[0, 2, 1, 0, 1, 3, 1, 2, 3, 2, 0, 3],
///     ..Default::default()
/// };
/// let chain = build_lods(&[part], &LodSettings::default(), &MeshLimits::default(), &|| false)?;
/// assert!(chain.levels.is_empty());
/// assert_eq!(chain.stop, Stop::Shape);
/// # Ok::<(), pragma_assets_mesh::MeshError>(())
/// ```
pub fn build_lods(
    parts: &[PartRef<'_>],
    settings: &LodSettings,
    limits: &MeshLimits,
    cancelled: &dyn Fn() -> bool,
) -> Result<LodChain, MeshError> {
    if !settings.is_valid() {
        return Err(MeshError::Settings);
    }
    let triangles = validate(parts, limits)?;
    if weld_bytes(parts) > limits.max_working_bytes {
        return Err(MeshError::Limit);
    }
    if cancelled() {
        return Err(MeshError::Cancelled);
    }
    let surface = weld(parts);
    let size = surface.size;
    let mut chain = LodChain {
        levels: vec![],
        triangles,
        radius: narrow(size * 0.5),
        stop: Stop::Complete,
    };
    if surface.faces.is_empty() {
        chain.stop = Stop::Shape;
        return Ok(chain);
    }
    if working_bytes(&surface, parts) > limits.max_working_bytes {
        return Err(MeshError::Limit);
    }
    let mut simplifier = Simplifier::new(surface, parts, settings.max_error.into(), cancelled)?;
    let mut left = *limits;
    let mut before = simplifier.faces();
    let mut error = 0.0f64;
    for _ in 0..settings.levels {
        let target = (before as f64 * f64::from(settings.ratio)) as usize;
        let end = simplifier.run(target.max(1), cancelled)?;
        chain.stop = match end {
            End::Target => Stop::Complete,
            End::Error => Stop::Error,
            End::Shape => Stop::Shape,
            End::Work => Stop::Limit,
        };
        let faces = simplifier.faces();
        if faces as f64 > before as f64 * LITTLE_GAIN {
            if end == End::Target {
                // The ratio asks for little.
                if faces == before {
                    chain.stop = Stop::Shape;
                    break;
                }
            } else {
                break;
            }
        }
        error = error.max(simplifier.error());
        let Some(parts) = extract(&simplifier, parts, &mut left) else {
            chain.stop = Stop::Limit;
            break;
        };
        chain.levels.push(Level {
            parts,
            triangles: faces,
            error: narrow(error * size),
        });
        before = faces;
        if end != End::Target {
            break;
        }
    }
    Ok(chain)
}

/// To `f32`, never infinite.
fn narrow(x: f64) -> f32 {
    x.min(f64::from(f32::MAX)) as f32
}

/// The bytes of a vertex with the attributes of `part`.
pub(crate) fn vertex_bytes(part: &PartRef<'_>) -> usize {
    [
        (part.normals.is_empty(), 12usize),
        (part.tangents.is_empty(), 16),
        (part.uv.is_empty(), 8),
        (part.colors.is_empty(), 16),
        (part.joints.is_empty(), 8),
        (part.weights.is_empty(), 16),
    ]
    .iter()
    .filter(|(empty, _)| !empty)
    .fold(12, |sum, (_, bytes)| sum.saturating_add(*bytes))
}

/// The faces that are left as parts with vertices of their own, in the order of their first use.
/// `None` if that is more than `left`, from which it is taken.
fn extract(
    simplifier: &Simplifier,
    input: &[PartRef<'_>],
    left: &mut MeshLimits,
) -> Option<Vec<Part>> {
    let mut number = vec![NONE; simplifier.wedge_count()];
    let mut vertices: Vec<Vec<Wedge>> = vec![vec![]; input.len()];
    let mut faces = vec![0usize; input.len()];
    for wedge in simplifier.live().flatten() {
        let source = simplifier.source(wedge);
        if at(&number, wedge) == NONE
            && let Some(list) = vertices.get_mut(source.part as usize)
        {
            put(&mut number, wedge, index(list.len()));
            list.push(source);
        }
        if let Some(n) = faces.get_mut(source.part as usize) {
            *n = n.saturating_add(1);
        }
    }
    for ((part, vertices), corners) in input.iter().zip(&vertices).zip(&faces) {
        let bytes = vertices
            .len()
            .checked_mul(vertex_bytes(part))?
            .checked_add(corners.checked_mul(4)?)?;
        left.max_level_bytes = left.max_level_bytes.checked_sub(bytes)?;
        left.max_level_vertices = left.max_level_vertices.checked_sub(vertices.len())?;
        left.max_level_triangles = left
            .max_level_triangles
            .checked_sub(corners.div_euclid(3))?;
    }
    let mut out: Vec<Part> = input
        .iter()
        .zip(&vertices)
        .zip(&faces)
        .map(|((part, vertices), corners)| gather(part, vertices, *corners))
        .collect();
    for wedge in simplifier.live().flatten() {
        if let Some(part) = out.get_mut(simplifier.source(wedge).part as usize) {
            part.indices.push(at(&number, wedge));
        }
    }
    Some(out)
}

fn gather(input: &PartRef<'_>, vertices: &[Wedge], corners: usize) -> Part {
    fn pick<T: Copy>(from: &[T], vertices: &[Wedge], which: fn(&Wedge) -> u32) -> Vec<T> {
        if from.is_empty() {
            return vec![];
        }
        let get = |w: &Wedge| from.get(which(w) as usize).copied();
        vertices.iter().filter_map(get).collect()
    }
    let place = |w: &Wedge| w.place;
    let looks = |w: &Wedge| w.looks;
    Part {
        positions: pick(input.positions, vertices, place),
        normals: pick(input.normals, vertices, looks),
        tangents: pick(input.tangents, vertices, looks),
        uv: pick(input.uv, vertices, looks),
        colors: pick(input.colors, vertices, looks),
        joints: pick(input.joints, vertices, place),
        weights: pick(input.weights, vertices, place),
        indices: Vec::with_capacity(corners),
    }
}
