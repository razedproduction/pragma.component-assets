//! From parts with corners of their own to one surface: positions that are equal become one
//! vertex, vertices that are equal in everything become one *wedge*. A smooth point of the
//! surface has one wedge; one on a texture seam, a hard edge or a border of parts has several.

use crate::math::{NONE, V3, add, at, dot, index, put, scale, sub};
use crate::{MeshError, MeshLimits, PartRef};
use std::cmp::Ordering;

/// Where the values of a wedge come from: vertices of its part.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Wedge {
    pub part: u32,
    /// Position and skin.
    pub place: u32,
    /// Everything else.
    pub looks: u32,
}

/// A face: its corners as wedges, counter-clockwise.
pub(crate) type Face = [u32; 3];

#[derive(Debug, Default)]
pub(crate) struct Surface {
    /// Positions, moved and scaled so that the bounding box has a diagonal of 1.
    pub positions: Vec<V3>,
    pub wedges: Vec<Wedge>,
    /// The vertex of each wedge.
    pub vertices: Vec<u32>,
    pub faces: Vec<Face>,
    /// Units of the input for each unit of `positions`.
    pub size: f64,
}

pub(crate) fn wide(p: [f32; 3]) -> V3 {
    p.map(f64::from)
}

fn all_finite<const N: usize>(values: &[[f32; N]]) -> bool {
    values.iter().flatten().all(|v| v.is_finite())
}

/// Checks everything that later steps rely on.
pub(crate) fn validate(parts: &[PartRef<'_>], limits: &MeshLimits) -> Result<usize, MeshError> {
    let (mut vertices, mut triangles) = (0usize, 0usize);
    for part in parts {
        vertices = vertices.saturating_add(part.positions.len());
        triangles = triangles.saturating_add(part.indices.len().div_euclid(3));
    }
    // Corners are counted in `u32`, below NONE.
    let most = (NONE as usize).div_euclid(4);
    if vertices > limits.max_vertices.min(most)
        || triangles > limits.max_triangles.min(most)
        || parts.len() > most
    {
        return Err(MeshError::Limit);
    }
    for (i, part) in parts.iter().enumerate() {
        let n = part.positions.len();
        let fits = |len: usize| len == 0 || len == n;
        if ![
            part.normals.len(),
            part.tangents.len(),
            part.uv.len(),
            part.colors.len(),
            part.joints.len(),
            part.weights.len(),
        ]
        .into_iter()
        .all(fits)
            || part.joints.len() != part.weights.len()
        {
            return Err(MeshError::Attributes { part: i });
        }
        if !part.indices.len().is_multiple_of(3) || part.indices.iter().any(|&v| v as usize >= n) {
            return Err(MeshError::Indices { part: i });
        }
        if !(all_finite(part.positions)
            && all_finite(part.normals)
            && all_finite(part.tangents)
            && all_finite(part.uv)
            && all_finite(part.colors)
            && all_finite(part.weights))
        {
            return Err(MeshError::NotFinite { part: i });
        }
    }
    Ok(triangles)
}

/// Bits that are equal for equal numbers: -0 becomes 0.
fn bits<const N: usize>(v: [f32; N]) -> [u32; N] {
    v.map(|x| (x + 0.0).to_bits())
}

fn compare<const N: usize>(values: &[[f32; N]], a: u32, b: u32) -> Ordering {
    match (values.get(a as usize), values.get(b as usize)) {
        (Some(a), Some(b)) => bits(*a).cmp(&bits(*b)),
        _ => Ordering::Equal,
    }
}

/// Orders vertices so that equal places, and in them equal parts and attributes, are neighbours.
struct Order<'a> {
    parts: &'a [PartRef<'a>],
}

impl Order<'_> {
    fn part(&self, i: u32) -> PartRef<'_> {
        self.parts.get(i as usize).copied().unwrap_or_default()
    }

    fn place(&self, a: (u32, u32), b: (u32, u32)) -> Ordering {
        let get = |(part, v): (u32, u32)| bits(at(self.part(part).positions, v));
        get(a).cmp(&get(b))
    }

    /// Among vertices of one place.
    fn looks(&self, a: (u32, u32), b: (u32, u32)) -> Ordering {
        a.0.cmp(&b.0).then_with(|| {
            let part = self.part(a.0);
            compare(part.normals, a.1, b.1)
                .then_with(|| compare(part.uv, a.1, b.1))
                .then_with(|| compare(part.colors, a.1, b.1))
                .then_with(|| compare(part.tangents, a.1, b.1))
        })
    }
}

/// Bytes [`weld`] needs at most.
pub(crate) fn weld_bytes(parts: &[PartRef<'_>]) -> usize {
    parts.iter().fold(0usize, |sum, part| {
        sum.saturating_add(part.positions.len().saturating_mul(28))
            .saturating_add(part.indices.len().saturating_mul(12))
    })
}

/// Joins equal vertices and leaves out triangles with less than three different places, repeated
/// triangles and vertices that no triangle uses.
pub(crate) fn weld(parts: &[PartRef<'_>]) -> Surface {
    let order = Order { parts };
    let mut offsets = Vec::with_capacity(parts.len());
    let mut all: Vec<(u32, u32)> = vec![];
    for (p, part) in (0u32..).zip(parts) {
        offsets.push(index(all.len()));
        all.extend((0..index(part.positions.len())).map(|v| (p, v)));
    }
    let count = all.len();
    all.sort_unstable_by(|&a, &b| {
        order
            .place(a, b)
            .then_with(|| order.looks(a, b))
            .then(a.cmp(&b))
    });
    // The first vertex of each group stands for it.
    let (mut place_of, mut looks_of) = (vec![0u32; count], vec![0u32; count]);
    let mut before: Option<((u32, u32), u32, u32)> = None;
    for &vertex in &all {
        let global = at(&offsets, vertex.0).saturating_add(vertex.1);
        let (place, looks) = match before {
            Some((last, place, looks)) if order.place(last, vertex).is_eq() => {
                let same = order.looks(last, vertex).is_eq();
                (place, if same { looks } else { global })
            }
            _ => (global, global),
        };
        put(&mut place_of, global, place);
        put(&mut looks_of, global, looks);
        before = Some((vertex, place, looks));
    }
    drop(all);

    // Triangles by their places, the smallest first, to find repeated ones.
    let mut keys: Vec<([u32; 3], u32, u32)> = vec![];
    for (p, part) in (0u32..).zip(parts) {
        let offset = at(&offsets, p);
        for (i, t) in (0u32..).zip(part.indices.as_chunks::<3>().0) {
            let [a, b, c] = t.map(|v| at(&place_of, offset.saturating_add(v)));
            if a != b && b != c && c != a {
                let first = a.min(b).min(c);
                let turned = if first == a {
                    [a, b, c]
                } else if first == b {
                    [b, c, a]
                } else {
                    [c, a, b]
                };
                keys.push((turned, p, i));
            }
        }
    }
    keys.sort_unstable();
    keys.dedup_by(|b, a| (a.0, a.1) == (b.0, b.1));
    keys.sort_unstable_by_key(|key| (key.1, key.2));

    // Numbers in the order of first use, so that neighbours are close in memory.
    let mut out = Surface::default();
    out.faces.reserve_exact(keys.len());
    let mut vertex_of = vec![NONE; count];
    let mut wedge_of = vec![NONE; count];
    for &(_, p, i) in &keys {
        let part = order.part(p);
        let offset = at(&offsets, p);
        let first = i.saturating_mul(3);
        let face = [0, 1, 2].map(|corner| {
            let local = at(part.indices, first.saturating_add(corner));
            let global = offset.saturating_add(local);
            let (place, looks) = (at(&place_of, global), at(&looks_of, global));
            if at(&wedge_of, looks) == NONE {
                if at(&vertex_of, place) == NONE {
                    put(&mut vertex_of, place, index(out.positions.len()));
                    out.positions.push(wide(at(part.positions, local)));
                }
                put(&mut wedge_of, looks, index(out.wedges.len()));
                out.vertices.push(at(&vertex_of, place));
                out.wedges.push(Wedge {
                    part: p,
                    place: local,
                    looks: local,
                });
            }
            at(&wedge_of, looks)
        });
        out.faces.push(face);
    }
    normalize(&mut out);
    out
}

/// Moves the bounding box to a diagonal of 1 around the origin.
fn normalize(surface: &mut Surface) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in &surface.positions {
        for ((lo, hi), x) in lo.iter_mut().zip(&mut hi).zip(p) {
            (*lo, *hi) = (lo.min(*x), hi.max(*x));
        }
    }
    let across = sub(hi, lo);
    let size = dot(across, across).sqrt();
    if size > 0.0 && size.is_finite() {
        surface.size = size;
        let middle = scale(add(lo, hi), 0.5);
        for p in &mut surface.positions {
            *p = scale(sub(*p, middle), 1.0 / size);
        }
    }
}
