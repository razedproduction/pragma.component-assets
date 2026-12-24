//! Edge collapses in the order of their error.
//!
//! A collapse moves a vertex with all its wedges onto a neighbour: the triangles at the edge
//! vanish, the others at the vertex follow. Each wedge either becomes one of the neighbour's or
//! keeps its looks at the new place, whichever is closer to the surface so far.

use crate::math::{
    Flat, NONE, V3, add, at, dot, index, normal, put, row, row_mut, scale, sub, unit,
};
use crate::quadric::{self, MAX_DIM, Point};
use crate::surface::{Surface, Wedge, wide};
use crate::{MeshError, PartRef};
use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;

/// What a difference of 1 in the looks counts as, as a fraction of the diagonal (DECISIONS #17).
const NORMAL: f64 = 0.05;
const COLOR: f64 = 0.3;
const SKIN: f64 = 0.5;
/// How much more a border counts than a surface of the same size.
const OPEN_BORDER: f64 = 10.0;
const PART_BORDER: f64 = 10.0;
/// Of the squared length of an edge: prefers short edges where the error says nothing.
const LENGTH: f64 = 1e-6;
/// A wedge joins one of its neighbour's at this small a loss, which saves a vertex.
const JOIN: f64 = 1e-10;
/// A triangle may turn by about 78 degrees in one step.
const TURN: f64 = 0.2;
/// The least sum of the cosines between a triangle and the normals of its three corners.
const FACING: f64 = 0.3;
/// The least height of a triangle over its longest side, squared: less is a line to `f32`.
const THIN: f64 = 1e-8;
/// Vertices with more triangles stay, which bounds the work at each step.
const MOST_FACES: usize = 64;
/// Distances to compute for each sample, on average, before the chain stops: ten times what the
/// test models need.
const WORK: u64 = 500;

/// Why no collapse is left, or not yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    Target,
    Error,
    Shape,
    Work,
}

/// The collapse a vertex would do next. Each vertex has at most one in the queue.
#[derive(Clone, Copy, Debug)]
struct Plan {
    cost: f64,
    from: u32,
    to: u32,
    /// The versions of both when it was made.
    seen: [u32; 2],
}

impl Ord for Plan {
    fn cmp(&self, other: &Self) -> Ordering {
        self.cost
            .total_cmp(&other.cost)
            .then(self.from.cmp(&other.from))
            .then(self.to.cmp(&other.to))
    }
}

impl PartialOrd for Plan {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Plan {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Plan {}

/// A vertex next to another, and the parts of the triangles at the edge.
#[derive(Clone, Copy, Debug)]
struct Neighbor {
    vertex: u32,
    faces: u32,
    parts: [u32; 2],
    /// Corners of one triangle: the wedge here and the one there.
    joins: [(u32, u32); 2],
}

/// How the looks of the input map to dimensions.
#[derive(Clone, Copy, Debug, Default)]
struct Layout {
    normals: bool,
    uv: bool,
    colors: bool,
    skin: bool,
}

impl Layout {
    fn new(parts: &[PartRef<'_>]) -> Self {
        let any = |has: fn(&PartRef<'_>) -> bool| parts.iter().any(has);
        Self {
            normals: any(|p| !p.normals.is_empty()),
            uv: any(|p| !p.uv.is_empty()),
            colors: any(|p| !p.colors.is_empty()),
            skin: any(|p| !p.weights.is_empty()),
        }
    }

    /// Dimensions without the position.
    fn extra(self) -> usize {
        let count = |has: bool, n: usize| if has { n } else { 0 };
        count(self.normals, 3)
            .saturating_add(count(self.uv, 2))
            .saturating_add(count(self.colors, 4))
            .saturating_add(count(self.skin, SKIN_DIM))
    }

    fn dimensions(self) -> usize {
        self.extra().saturating_add(3)
    }
}

const SKIN_DIM: usize = 4;

/// Lists that every step fills anew.
#[derive(Debug, Default)]
struct Scratch {
    ring: Vec<Neighbor>,
    ring_to: Vec<Neighbor>,
    parts: Vec<u32>,
    /// The third corners of the triangles that vanish.
    tips: Vec<u32>,
    facing: Vec<(u32, V3)>,
    wedges: Vec<u32>,
    wedges_to: Vec<u32>,
    plans: Vec<(f64, Neighbor)>,
    faces: Vec<(u32, Flat)>,
    moved: Vec<(u32, u32, f64)>,
    corners: Vec<u32>,
}

pub(crate) struct Simplifier {
    m: usize,
    /// The last dimensions are the skin.
    skin: bool,
    stride: usize,
    max_error2: f64,

    positions: Vec<V3>,
    /// First corner of each vertex and the number of its triangles.
    heads: Vec<u32>,
    counts: Vec<u32>,
    versions: Vec<u32>,
    locked: Vec<bool>,
    queued: Vec<bool>,

    /// By corner: corner `3 f + i` is that of face `f`.
    vertices: Vec<u32>,
    wedges: Vec<u32>,
    next: Vec<u32>,
    alive: Vec<bool>,

    sources: Vec<Wedge>,
    looks: Vec<f64>,
    /// The tangent has a negative hand.
    mirrored: Vec<bool>,
    /// The side a triangle at this wedge should face.
    facing: Vec<V3>,
    quadrics: Vec<f64>,
    /// The error of each wedge where it is.
    standing: Vec<f64>,
    /// The sum of those of each vertex.
    vertex_standing: Vec<f64>,

    /// Points of the original, and of each the nearest face known, as lists by face.
    samples: Vec<[f32; 3]>,
    sample_next: Vec<u32>,
    sample_heads: Vec<u32>,
    distances: Vec<f32>,

    part_faces: Vec<u32>,
    faces: usize,
    queue: BinaryHeap<Reverse<Plan>>,
    work: u64,
    deviation2: f64,
    scratch: Scratch,
}

fn next_corner(c: u32) -> u32 {
    if c % 3 == 2 {
        c.saturating_sub(2)
    } else {
        c.saturating_add(1)
    }
}

fn previous_corner(c: u32) -> u32 {
    next_corner(next_corner(c))
}

fn face_of(c: u32) -> u32 {
    c.div_euclid(3)
}

/// The square of twice the area over the square of the longest side.
fn thinness(t: [V3; 3]) -> f64 {
    let n = normal(t);
    let [a, b, c] = t;
    let longest = [sub(b, a), sub(c, b), sub(a, c)]
        .into_iter()
        .map(|e| dot(e, e))
        .fold(0.0, f64::max);
    if longest > 0.0 {
        dot(n, n) / (longest * longest)
    } else {
        0.0
    }
}

/// Bytes a [`Simplifier`] holds at most, its setup included.
pub(crate) fn working_bytes(surface: &Surface, parts: &[PartRef<'_>]) -> usize {
    let layout = Layout::new(parts);
    let numbers = quadric::stride(layout.dimensions()).saturating_add(layout.extra());
    let wedge = numbers.saturating_mul(8).saturating_add(12 + 4 + 24 + 8);
    let vertex = 24usize + 4 * 3 + 2 + 32 + 24 + 8;
    // Edges while they are sorted, corners, and three samples a face with borders everywhere.
    let face = 3usize * 16 + 3 * 12 + 1 + 4 + 12 + 3 * 20;
    surface
        .wedges
        .len()
        .saturating_mul(wedge)
        .saturating_add(surface.positions.len().saturating_mul(vertex))
        .saturating_add(surface.faces.len().saturating_mul(face))
}

/// Where the skin of a wedge lies: the mean of its joints' centres by weight, and in a fourth
/// dimension a number that differs from joint to joint, for joints with one centre.
struct Skin {
    centers: Vec<V3>,
}

impl Skin {
    fn new(surface: &Surface, parts: &[PartRef<'_>]) -> Self {
        let mut sums: Vec<(V3, f64)> = vec![];
        for (wedge, &vertex) in surface.wedges.iter().zip(&surface.vertices) {
            for (joint, weight) in influences(parts, wedge) {
                if sums.len() <= joint {
                    sums.resize(joint.saturating_add(1), Default::default());
                }
                if let Some((sum, total)) = sums.get_mut(joint) {
                    *sum = add(*sum, scale(at(&surface.positions, vertex), weight));
                    *total += weight;
                }
            }
        }
        let center = |(sum, total): (V3, f64)| {
            if total > 0.0 {
                scale(sum, 1.0 / total)
            } else {
                [0.0; 3]
            }
        };
        Self {
            centers: sums.into_iter().map(center).collect(),
        }
    }

    fn place(&self, parts: &[PartRef<'_>], wedge: &Wedge) -> [f64; SKIN_DIM] {
        let mut out = [0.0; SKIN_DIM];
        let mut total = 0.0;
        for (joint, weight) in influences(parts, wedge) {
            let [x, y, z] = self.centers.get(joint).copied().unwrap_or_default();
            let turned = u16::try_from(joint).unwrap_or_default().reverse_bits();
            let own = f64::from(turned) / 65536.0;
            for (o, value) in out.iter_mut().zip([x, y, z, own]) {
                *o += weight * value;
            }
            total += weight;
        }
        if total > 0.0 {
            out.map(|x| x / total * SKIN)
        } else {
            [0.0; SKIN_DIM]
        }
    }
}

fn is_mirrored(parts: &[PartRef<'_>], wedge: &Wedge) -> bool {
    let part = parts.get(wedge.part as usize);
    let tangent = part.and_then(|p| p.tangents.get(wedge.looks as usize));
    tangent.is_some_and(|t| t[3] < 0.0)
}

/// Joints with a weight above zero.
fn influences(parts: &[PartRef<'_>], wedge: &Wedge) -> impl Iterator<Item = (usize, f64)> + use<> {
    let part = parts.get(wedge.part as usize).copied().unwrap_or_default();
    let get = |i: u32| {
        let (joints, weights) = (part.joints.get(i as usize), part.weights.get(i as usize));
        joints.copied().zip(weights.copied()).unwrap_or_default()
    };
    let (joints, weights) = get(wedge.place);
    joints
        .into_iter()
        .zip(weights)
        .filter(|(_, w)| *w > 0.0)
        .map(|(j, w)| (usize::from(j), f64::from(w)))
}

/// For each part the length on the surface that a unit of texture coordinates covers, on
/// average: a slip of the texture then counts by how far it slips.
fn texture_scales(surface: &Surface, parts: &[PartRef<'_>]) -> Vec<f64> {
    let mut areas = vec![(0.0f64, 0.0f64); parts.len()];
    for face in &surface.faces {
        let corners = face.map(|w| at(&surface.wedges, w));
        let place = face.map(|w| at(&surface.positions, at(&surface.vertices, w)));
        let n = normal(place);
        let part = corners[0].part as usize;
        let Some(uv) = parts.get(part).map(|p| p.uv).filter(|uv| !uv.is_empty()) else {
            continue;
        };
        let [a, b, c] = corners.map(|w| at(uv, w.looks).map(f64::from));
        let turn = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if let Some((area, texture)) = areas.get_mut(part) {
            *area += dot(n, n).sqrt();
            *texture += turn.abs();
        }
    }
    let scale = |(area, texture): (f64, f64)| {
        let s = (area / texture).sqrt();
        if s.is_finite() { s } else { 0.0 }
    };
    areas.into_iter().map(scale).collect()
}

impl Simplifier {
    pub(crate) fn new(
        surface: Surface,
        parts: &[PartRef<'_>],
        max_error: f64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self, MeshError> {
        let layout = Layout::new(parts);
        let (m, extra) = (layout.dimensions(), layout.extra());
        let stride = quadric::stride(m);
        let (count, wedge_count, face_count) = (
            surface.positions.len(),
            surface.wedges.len(),
            surface.faces.len(),
        );

        let scales = texture_scales(&surface, parts);
        let skin = Skin::new(&surface, parts);
        let mut looks = Vec::with_capacity(wedge_count.saturating_mul(extra));
        for wedge in &surface.wedges {
            let part = parts.get(wedge.part as usize).copied().unwrap_or_default();
            let i = wedge.looks as usize;
            if layout.normals {
                let n = part.normals.get(i).copied().unwrap_or_default();
                looks.extend(scale(unit(wide(n)), NORMAL));
            }
            if layout.uv {
                let uv = part.uv.get(i).copied().unwrap_or_default();
                let s = scales.get(wedge.part as usize).copied().unwrap_or_default();
                looks.extend(uv.map(|x| f64::from(x) * s));
            }
            if layout.colors {
                let color = part.colors.get(i).copied().unwrap_or_default();
                looks.extend(color.map(|x| f64::from(x) * COLOR));
            }
            if layout.skin {
                looks.extend(skin.place(parts, wedge));
            }
        }

        let mut out = Self {
            m,
            skin: layout.skin,
            stride,
            max_error2: max_error * max_error,
            heads: vec![NONE; count],
            counts: vec![0; count],
            versions: vec![0; count],
            locked: vec![false; count],
            queued: vec![false; count],
            vertices: Vec::with_capacity(face_count.saturating_mul(3)),
            wedges: Vec::with_capacity(face_count.saturating_mul(3)),
            next: Vec::with_capacity(face_count.saturating_mul(3)),
            alive: vec![true; face_count],
            looks,
            mirrored: surface
                .wedges
                .iter()
                .map(|w| is_mirrored(parts, w))
                .collect(),
            facing: vec![[0.0; 3]; wedge_count],
            quadrics: vec![0.0; wedge_count.saturating_mul(stride)],
            standing: vec![0.0; wedge_count],
            vertex_standing: vec![0.0; count],
            samples: vec![],
            sample_next: vec![],
            sample_heads: vec![NONE; face_count],
            distances: vec![],
            part_faces: vec![0; parts.len()],
            faces: face_count,
            queue: BinaryHeap::with_capacity(count),
            work: 0,
            deviation2: 0.0,
            scratch: Scratch::default(),
            positions: surface.positions,
            sources: surface.wedges,
        };
        for &wedge in surface.faces.iter().flatten() {
            let vertex = at(&surface.vertices, wedge);
            let corner = index(out.vertices.len());
            out.vertices.push(vertex);
            out.wedges.push(wedge);
            out.next.push(at(&out.heads, vertex));
            put(&mut out.heads, vertex, corner);
            let n = at(&out.counts, vertex).saturating_add(1);
            put(&mut out.counts, vertex, n);
        }
        out.facing(&surface.vertices, parts);
        out.add_faces();
        out.add_edges();
        out.work = (out.samples.len() as u64).saturating_mul(WORK);
        if cancelled() {
            return Err(MeshError::Cancelled);
        }
        for w in 0..index(wedge_count) {
            let x = out.point(w, at(&surface.vertices, w));
            let e = quadric::error(row(&out.quadrics, stride, w), m, &x);
            put(&mut out.standing, w, e);
            let v = at(&surface.vertices, w);
            let sum = at(&out.vertex_standing, v) + e;
            put(&mut out.vertex_standing, v, sum);
        }
        for v in 0..index(count) {
            if v % 4096 == 0 && cancelled() {
                return Err(MeshError::Cancelled);
            }
            out.plan(v);
        }
        Ok(out)
    }

    fn place(&self, corner: u32) -> V3 {
        at(&self.positions, at(&self.vertices, corner))
    }

    fn triangle(&self, face: u32) -> [V3; 3] {
        let c = face.saturating_mul(3);
        [c, c.saturating_add(1), c.saturating_add(2)].map(|c| self.place(c))
    }

    /// Position and looks of a wedge as if it were at `vertex`.
    fn point(&self, wedge: u32, vertex: u32) -> Point {
        let mut out = [0.0; MAX_DIM];
        let looks = row(&self.looks, self.m.saturating_sub(3), wedge);
        let place = at(&self.positions, vertex);
        for (o, x) in out.iter_mut().zip(place.iter().chain(looks)) {
            *o = *x;
        }
        out
    }

    fn quadric(&self, wedge: u32) -> &[f64] {
        row(&self.quadrics, self.stride, wedge)
    }

    /// The sides the wedges face: their normals, or the mean of the triangles at the vertex.
    fn facing(&mut self, vertices: &[u32], parts: &[PartRef<'_>]) {
        let mut sums = vec![[0.0; 3]; self.positions.len()];
        for face in 0..index(self.alive.len()) {
            let n = normal(self.triangle(face));
            let c = face.saturating_mul(3);
            for corner in [c, c.saturating_add(1), c.saturating_add(2)] {
                let v = at(&self.vertices, corner);
                let sum = add(at(&sums, v), n);
                put(&mut sums, v, sum);
            }
        }
        for (w, &v) in (0u32..).zip(vertices) {
            let source = at(&self.sources, w);
            let part = parts.get(source.part as usize);
            let given = part.and_then(|p| p.normals.get(source.looks as usize));
            let given = given.map(|n| unit(wide(*n))).filter(|n| *n != [0.0; 3]);
            put(&mut self.facing, w, given.unwrap_or(unit(at(&sums, v))));
        }
    }

    /// The quadric of every face at its wedges, by area.
    fn add_faces(&mut self) {
        for face in 0..index(self.alive.len()) {
            let first = face.saturating_mul(3);
            let corners = [first, first.saturating_add(1), first.saturating_add(2)];
            let n = normal(corners.map(|c| self.place(c)));
            let area = dot(n, n).sqrt() * 0.5;
            let wedges = corners.map(|c| at(&self.wedges, c));
            let part = at(&self.sources, wedges[0]).part;
            let faces = at(&self.part_faces, part).saturating_add(1);
            put(&mut self.part_faces, part, faces);
            if area > 0.0 {
                let [a, b, c] =
                    corners.map(|c| self.point(at(&self.wedges, c), at(&self.vertices, c)));
                for w in wedges {
                    let q = row_mut(&mut self.quadrics, self.stride, w);
                    quadric::add_triangle(q, self.m, [&a, &b, &c], area / 3.0);
                }
            }
        }
    }

    /// Walks the edges: planes that hold borders in place, vertices that must stay, and samples.
    fn add_edges(&mut self) {
        // Smaller vertex, larger one, corner where it starts.
        let mut edges: Vec<(u32, u32, u32)> = Vec::with_capacity(self.vertices.len());
        for corner in 0..index(self.vertices.len()) {
            let a = at(&self.vertices, corner);
            let b = at(&self.vertices, next_corner(corner));
            edges.push((a.min(b), a.max(b), corner));
        }
        edges.sort_unstable();
        let mut sampled = vec![false; self.positions.len()];
        for group in edges.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
            let Some(&(a, b, corner)) = group.first() else {
                continue;
            };
            let part = |c: u32| at(&self.sources, at(&self.wedges, c)).part;
            let weight = match group {
                [_] => OPEN_BORDER,
                [(_, _, c), (_, _, d)] if at(&self.vertices, *c) != at(&self.vertices, *d) => {
                    if part(*c) == part(*d) {
                        0.0
                    } else {
                        PART_BORDER
                    }
                }
                // More than two triangles, or two that disagree on what is outside.
                _ => {
                    put(&mut self.locked, a, true);
                    put(&mut self.locked, b, true);
                    0.0
                }
            };
            if weight > 0.0 {
                for &(_, _, corner) in group {
                    self.hold(corner, weight);
                }
            }
            let (pa, pb) = (at(&self.positions, a), at(&self.positions, b));
            self.sample(face_of(corner), scale(add(pa, pb), 0.5));
            for (v, p) in [(a, pa), (b, pb)] {
                if !at(&sampled, v) {
                    put(&mut sampled, v, true);
                    self.sample(face_of(corner), p);
                }
            }
        }
    }

    /// Adds the plane through the edge that starts at `corner`, upright on its triangle.
    fn hold(&mut self, corner: u32, weight: f64) {
        let other = next_corner(corner);
        let (a, b) = (self.place(corner), self.place(other));
        let edge = sub(b, a);
        let n = unit(crate::math::cross(
            unit(edge),
            unit(normal(self.triangle(face_of(corner)))),
        ));
        for c in [corner, other] {
            let q = row_mut(&mut self.quadrics, self.stride, at(&self.wedges, c));
            quadric::add_plane(q, self.m, n, a, weight * dot(edge, edge));
        }
    }

    fn sample(&mut self, face: u32, p: V3) {
        let i = index(self.samples.len());
        self.samples.push(p.map(|x| x as f32));
        self.distances.push(0.0);
        self.sample_next.push(at(&self.sample_heads, face));
        put(&mut self.sample_heads, face, i);
    }

    fn corners(&self, vertex: u32) -> impl Iterator<Item = u32> + '_ {
        let step = |c: u32| Some(c).filter(|c| *c != NONE);
        std::iter::successors(step(at(&self.heads, vertex)), move |&c| {
            step(at(&self.next, c))
        })
    }

    fn part_of(&self, corner: u32) -> u32 {
        at(&self.sources, at(&self.wedges, corner)).part
    }

    fn neighbors(&self, vertex: u32, out: &mut Vec<Neighbor>) {
        out.clear();
        for corner in self.corners(vertex) {
            let here = at(&self.wedges, corner);
            let part = at(&self.sources, here).part;
            for c in [next_corner(corner), previous_corner(corner)] {
                let v = at(&self.vertices, c);
                let join = (here, at(&self.wedges, c));
                if let Some(n) = out.iter_mut().find(|n| n.vertex == v) {
                    n.faces = n.faces.saturating_add(1);
                    n.parts[1] = part;
                    n.joins[1] = join;
                } else {
                    out.push(Neighbor {
                        vertex: v,
                        faces: 1,
                        parts: [part; 2],
                        joins: [join; 2],
                    });
                }
            }
        }
    }

    fn distinct_wedges(&self, vertex: u32, out: &mut Vec<u32>) {
        out.clear();
        for corner in self.corners(vertex) {
            let w = at(&self.wedges, corner);
            if !out.contains(&w) {
                out.push(w);
            }
        }
    }

    /// The point of `wedge` with its own looks at `to`, with the skin of `like`, which is there.
    fn moved(&self, wedge: u32, like: u32, to: u32) -> Point {
        let mut out = self.point(wedge, to);
        let there = self.point(like, to);
        let skin = if self.skin { SKIN_DIM } else { 0 };
        let start = self.m.saturating_sub(skin);
        for (o, x) in out.iter_mut().zip(&there).take(self.m).skip(start) {
            *o = *x;
        }
        out
    }

    /// What becomes of `wedge` at the vertex of `to`: the wedge there that it joins, or NONE if it
    /// keeps its looks, with the error by its own quadric. `None` if its part does not reach there.
    ///
    /// A wedge that has a triangle with one of the wedges there goes on in that one, so that a
    /// smooth surface stays smooth. Others, across a seam or a hard edge, take what is closest.
    fn target(&self, wedge: u32, to: &Neighbor, there: &[u32]) -> Option<(u32, f64)> {
        let q = self.quadric(wedge);
        let hand = at(&self.mirrored, wedge);
        // A tangent space of the other hand would turn normal maps inside out.
        let error = |w: u32| {
            (at(&self.mirrored, w) == hand)
                .then(|| quadric::error(q, self.m, &self.point(w, to.vertex)))
        };
        let better = |best: Option<(u32, f64)>, w: u32| match (best, error(w)) {
            (Some((_, least)), Some(e)) if e >= least => best,
            (_, Some(e)) => Some((w, e)),
            _ => best,
        };
        let [first, second] = to.joins;
        let mut best = None;
        if first.0 == wedge {
            best = better(best, first.1);
        }
        if second.0 == wedge && second != first {
            best = better(best, second.1);
        }
        if best.is_some() {
            return best;
        }
        let part = at(&self.sources, wedge).part;
        let same = |w: &&u32| at(&self.sources, **w).part == part;
        let best = there.iter().filter(same).copied().fold(None, better);
        let like = *there.iter().find(same)?;
        let kept = quadric::error(q, self.m, &self.moved(wedge, like, to.vertex));
        match best {
            Some((w, joined)) if joined <= kept + JOIN * quadric::weight(q) => Some((w, joined)),
            _ => Some((NONE, kept)),
        }
    }

    /// The mean squared deviation after a wedge went to its target. Not more than the area that
    /// it speaks for: what a patch smaller than a pixel shows cannot be wrong by more than that.
    fn mean(&self, wedge: u32, target: u32, error: f64) -> f64 {
        let mut error = error;
        let mut weight = quadric::weight(self.quadric(wedge));
        if target != NONE {
            error += at(&self.standing, target);
            weight += quadric::weight(self.quadric(target));
        }
        if weight > 0.0 {
            (error / weight).min(3.0 * weight)
        } else {
            0.0
        }
    }

    /// Queues the best collapse of a vertex, if it has one.
    fn plan(&mut self, from: u32) {
        let mut s = std::mem::take(&mut self.scratch);
        if let Some((cost, to)) = self.best(from, false, &mut s) {
            put(&mut self.queued, from, true);
            self.queue.push(Reverse(Plan {
                cost,
                from,
                to,
                seen: [at(&self.versions, from), at(&self.versions, to)],
            }));
        }
        self.scratch = s;
    }

    /// The cheapest collapse that keeps the shape, within the largest error unless `any_error`.
    fn best(&self, from: u32, any_error: bool, s: &mut Scratch) -> Option<(f64, u32)> {
        let count = at(&self.counts, from) as usize;
        if at(&self.locked, from) || count == 0 || count > MOST_FACES {
            return None;
        }
        self.neighbors(from, &mut s.ring);
        self.distinct_wedges(from, &mut s.wedges);
        s.parts.clear();
        for &w in &s.wedges {
            let part = at(&self.sources, w).part;
            if !s.parts.contains(&part) {
                s.parts.push(part);
            }
        }
        let border = s.ring.iter().any(|n| n.faces == 1);
        let here = at(&self.positions, from);
        s.plans.clear();
        for n in &s.ring {
            // Borders shrink along themselves only, open ones and those of parts.
            if border && n.faces != 1 || !s.parts.iter().all(|p| n.parts.contains(p)) {
                continue;
            }
            let faces = (at(&self.counts, n.vertex) as usize).saturating_add(count);
            if faces.saturating_sub(n.faces as usize) > MOST_FACES {
                continue;
            }
            if s.wedges.len() > 1 {
                self.distinct_wedges(n.vertex, &mut s.wedges_to);
            }
            let mut cost = at(&self.vertex_standing, n.vertex);
            let mut weight = 0.0;
            let mut within = true;
            for &w in &s.wedges {
                let Some((target, e)) = self.target(w, n, &s.wedges_to) else {
                    cost = f64::NAN;
                    break;
                };
                within &= self.mean(w, target, e) <= self.max_error2;
                cost += e;
                weight += quadric::weight(self.quadric(w));
            }
            let edge = sub(at(&self.positions, n.vertex), here);
            cost += LENGTH * weight * dot(edge, edge);
            if !cost.is_finite() {
                continue;
            }
            if within || any_error {
                s.plans.push((cost, *n));
            }
        }
        s.plans
            .sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.vertex.cmp(&b.1.vertex)));
        let plans = std::mem::take(&mut s.plans);
        let found = plans.iter().find(|(_, n)| self.is_valid(from, n, s));
        let found = found.map(|(cost, n)| (*cost, n.vertex));
        s.plans = plans;
        found
    }

    /// Whether the surface keeps its topology and no triangle turns over. `s.ring` is that of
    /// `from`.
    fn is_valid(&self, from: u32, to: &Neighbor, s: &mut Scratch) -> bool {
        self.neighbors(to.vertex, &mut s.ring_to);
        // The two may share only the tips of the triangles at their edge.
        let shared = |v: u32| s.ring_to.iter().any(|n| n.vertex == v);
        let common = s.ring.iter().filter(|n| shared(n.vertex)).count();
        if common != to.faces as usize {
            return false;
        }
        let target = at(&self.positions, to.vertex);
        s.facing.clear();
        self.distinct_wedges(to.vertex, &mut s.wedges_to);
        for &w in &s.wedges {
            let becomes = self.target(w, to, &s.wedges_to);
            let joined = becomes.map(|(t, _)| t).filter(|t| *t != NONE);
            s.facing.push((w, at(&self.facing, joined.unwrap_or(w))));
        }
        let mut left = 0usize;
        for corner in self.corners(from) {
            let (b, c) = (next_corner(corner), previous_corner(corner));
            let (vb, vc) = (at(&self.vertices, b), at(&self.vertices, c));
            if vb == to.vertex || vc == to.vertex {
                // Each part keeps a triangle.
                let part = self.part_of(corner);
                let gone = if to.parts[0] == to.parts[1] {
                    to.faces
                } else {
                    1
                };
                if at(&self.part_faces, part) <= gone {
                    return false;
                }
                continue;
            }
            left = left.saturating_add(1);
            // It would lie on a triangle that is there: the last two sides of a closed piece.
            if shared(vb) && shared(vc) {
                return false;
            }
            let rest = [self.place(b), self.place(c)];
            let (old, new) = (
                [self.place(corner), rest[0], rest[1]],
                [target, rest[0], rest[1]],
            );
            if thinness(new) < THIN && thinness(old) >= THIN {
                return false;
            }
            let (before, after) = (normal(old), normal(new));
            let (before2, after2) = (dot(before, before), dot(after, after));
            if before2 > 0.0 {
                if after2 <= 0.0 || dot(before, after) <= TURN * before2.sqrt() * after2.sqrt() {
                    return false;
                }
                let facing = |c: u32| at(&self.facing, at(&self.wedges, c));
                let rest = add(facing(b), facing(c));
                let w = at(&self.wedges, corner);
                let there = s.facing.iter().find(|f| f.0 == w).map(|f| f.1);
                let old = dot(before, add(rest, facing(corner)));
                let new = dot(after, add(rest, there.unwrap_or_default()));
                let faces = |sum: f64, area2: f64| sum > FACING * area2.sqrt();
                if faces(old, before2) && !faces(new, after2) || old > 0.0 && new <= 0.0 {
                    return false;
                }
            }
        }
        left > 0
    }

    /// Finds the nearest of the changed triangles for each sample of the old ones. False if one
    /// is too far away.
    fn follow(&mut self, from: u32, to: u32, s: &mut Scratch) -> bool {
        s.faces.clear();
        s.moved.clear();
        s.corners.clear();
        s.corners.extend(self.corners(from));
        let target = at(&self.positions, to);
        for &corner in &s.corners {
            let (b, c) = (next_corner(corner), previous_corner(corner));
            if at(&self.vertices, b) != to && at(&self.vertices, c) != to {
                let t = [target, self.place(b), self.place(c)];
                s.faces.push((face_of(corner), Flat::new(t)));
            }
        }
        for &corner in &s.corners {
            let mut sample = at(&self.sample_heads, face_of(corner));
            while sample != NONE {
                let p = wide(at(&self.samples, sample));
                let mut best = (f64::INFINITY, NONE);
                for (face, t) in &s.faces {
                    if let Some(d) = t.nearer(p, best.0) {
                        best = (d, *face);
                    }
                }
                self.work = self.work.saturating_sub(s.faces.len() as u64);
                if best.0 > self.max_error2 || best.1 == NONE {
                    return false;
                }
                s.moved.push((sample, best.1, best.0));
                sample = at(&self.sample_next, sample);
            }
        }
        true
    }

    fn relink(&mut self, vertex: u32, corners: &[u32]) {
        let mut head = NONE;
        let mut count = 0u32;
        for &corner in corners {
            if at(&self.alive, face_of(corner)) {
                put(&mut self.next, corner, head);
                head = corner;
                count = count.saturating_add(1);
            }
        }
        put(&mut self.heads, vertex, head);
        put(&mut self.counts, vertex, count);
    }

    /// Does a collapse that was planned and is still valid. False if it is too far off.
    fn collapse(&mut self, from: u32, to: u32, s: &mut Scratch) -> bool {
        self.neighbors(from, &mut s.ring);
        let Some(neighbor) = s.ring.iter().find(|n| n.vertex == to).copied() else {
            return false;
        };
        if !self.follow(from, to, s) {
            return false;
        }
        for &corner in &s.corners {
            put(&mut self.sample_heads, face_of(corner), NONE);
        }
        for &(sample, face, d) in &s.moved {
            put(&mut self.distances, sample, d.sqrt() as f32);
            put(&mut self.sample_next, sample, at(&self.sample_heads, face));
            put(&mut self.sample_heads, face, sample);
        }

        self.distinct_wedges(from, &mut s.wedges);
        self.distinct_wedges(to, &mut s.wedges_to);
        for &w in &s.wedges {
            let Some((target, e)) = self.target(w, &neighbor, &s.wedges_to) else {
                continue;
            };
            self.deviation2 = self.deviation2.max(self.mean(w, target, e));
            if target == NONE {
                self.move_wedge(w, to, &s.wedges_to);
                continue;
            }
            let mut moved = [0.0; quadric::stride(MAX_DIM)];
            for (x, q) in moved.iter_mut().zip(self.quadric(w)) {
                *x = *q;
            }
            quadric::merge(row_mut(&mut self.quadrics, self.stride, target), &moved);
            for &corner in &s.corners {
                if at(&self.wedges, corner) == w {
                    put(&mut self.wedges, corner, target);
                }
            }
        }

        s.tips.clear();
        for &corner in &s.corners {
            let (b, c) = (next_corner(corner), previous_corner(corner));
            let (vb, vc) = (at(&self.vertices, b), at(&self.vertices, c));
            if vb == to || vc == to {
                put(&mut self.alive, face_of(corner), false);
                self.faces = self.faces.saturating_sub(1);
                let part = self.part_of(corner);
                let left = at(&self.part_faces, part).saturating_sub(1);
                put(&mut self.part_faces, part, left);
                s.tips.push(if vb == to { vc } else { vb });
            } else {
                put(&mut self.vertices, corner, to);
            }
        }
        let mut corners = std::mem::take(&mut s.corners);
        corners.extend(self.corners(to));
        self.relink(from, &[]);
        self.relink(to, &corners);
        for &tip in &s.tips {
            // The list of a vertex with too many triangles is not walked, so it can wait.
            let left = at(&self.counts, tip).saturating_sub(1);
            put(&mut self.counts, tip, left);
            if left as usize <= MOST_FACES {
                corners.clear();
                corners.extend(self.corners(tip));
                self.relink(tip, &corners);
            }
        }
        s.corners = corners;

        self.distinct_wedges(to, &mut s.wedges_to);
        let mut sum = 0.0;
        for &w in &s.wedges_to {
            let e = quadric::error(self.quadric(w), self.m, &self.point(w, to));
            put(&mut self.standing, w, e);
            sum += e;
        }
        put(&mut self.vertex_standing, to, sum);
        let bumped = at(&self.versions, from).wrapping_add(1);
        put(&mut self.versions, from, bumped);
        true
    }

    /// Takes a wedge along to a vertex with its looks, and with place and skin from there.
    fn move_wedge(&mut self, wedge: u32, to: u32, there: &[u32]) {
        let part = at(&self.sources, wedge).part;
        let same = |w: &&u32| at(&self.sources, **w).part == part;
        let Some(&like) = there.iter().find(same) else {
            return;
        };
        let x = self.moved(wedge, like, to);
        let extra = self.m.saturating_sub(3);
        let looks = row_mut(&mut self.looks, extra, wedge);
        for (o, x) in looks.iter_mut().zip(x.iter().skip(3)) {
            *o = *x;
        }
        let place = at(&self.sources, like).place;
        if let Some(source) = self.sources.get_mut(wedge as usize) {
            source.place = place;
        }
    }

    /// Collapses edges until `target` faces are left.
    pub(crate) fn run(
        &mut self,
        target: usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<End, MeshError> {
        let mut steps = 0u32;
        while self.faces > target {
            if self.work == 0 {
                return Ok(End::Work);
            }
            steps = steps.wrapping_add(1);
            if steps.is_multiple_of(1024) && cancelled() {
                return Err(MeshError::Cancelled);
            }
            let Some(Reverse(plan)) = self.queue.pop() else {
                let mut s = std::mem::take(&mut self.scratch);
                let all = 0..index(self.positions.len());
                let mut allowed = all.map(|v| self.best(v, true, &mut s).is_some());
                let end = if allowed.any(|a| a) {
                    End::Error
                } else {
                    End::Shape
                };
                self.scratch = s;
                return Ok(end);
            };
            put(&mut self.queued, plan.from, false);
            let seen = [at(&self.versions, plan.from), at(&self.versions, plan.to)];
            if seen != plan.seen {
                self.plan(plan.from);
                continue;
            }
            let mut s = std::mem::take(&mut self.scratch);
            let done = self.collapse(plan.from, plan.to, &mut s);
            if !done {
                // Until something changes around it.
                self.scratch = s;
                continue;
            }
            self.neighbors(plan.to, &mut s.ring);
            let mut changed: Vec<u32> = std::mem::take(&mut s.corners);
            changed.clear();
            changed.push(plan.to);
            changed.extend(s.ring.iter().map(|n| n.vertex));
            self.scratch = s;
            for &v in &changed {
                let version = at(&self.versions, v).wrapping_add(1);
                put(&mut self.versions, v, version);
            }
            for &v in &changed {
                if !at(&self.queued, v) {
                    self.plan(v);
                }
            }
            self.scratch.corners = changed;
        }
        Ok(End::Target)
    }

    pub(crate) fn faces(&self) -> usize {
        self.faces
    }

    /// The error so far, with a diagonal of 1.
    pub(crate) fn error(&self) -> f64 {
        let far = self.distances.iter().fold(0.0f32, |far, d| far.max(*d));
        f64::from(far).max(self.deviation2.sqrt())
    }

    /// The faces that are left, in the order of the input.
    pub(crate) fn live(&self) -> impl Iterator<Item = [u32; 3]> + '_ {
        let corners = self.wedges.as_chunks::<3>().0;
        corners
            .iter()
            .zip(&self.alive)
            .filter_map(|(face, alive)| alive.then_some(*face))
    }

    pub(crate) fn source(&self, wedge: u32) -> Wedge {
        at(&self.sources, wedge)
    }

    pub(crate) fn wedge_count(&self) -> usize {
        self.sources.len()
    }
}
