//! Neutral glTF skins and local animation tracks.
use super::{MeshData, Node};
use gltf::accessor::{DataType::*, Dimensions::*};
use gltf::animation::{Property, util::ReadOutputs};
use pragma_assets_core::Stage::{self, Validate as V};
use std::collections::BTreeSet;

type Matrix = [[f32; 4]; 4];

/// Local rest transform before animation, composed as T · R · S.
#[derive(Clone, Debug, PartialEq)]
pub struct Trs {
    /// Translation in metres.
    pub translation: [f32; 3],
    /// Unit quaternion in xyzw order.
    pub rotation: [f32; 4],
    /// Signed scale.
    pub scale: [f32; 3],
}

/// One skin. Palette order is independent of hierarchy order.
#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    /// Optional label.
    pub name: Option<String>,
    /// Explicit skeleton root node, if supplied.
    pub skeleton: Option<usize>,
    /// Node indices in palette order.
    pub joints: Vec<usize>,
    /// One column-major matrix per joint, identity when omitted.
    pub inverse_bind_matrices: Vec<Matrix>,
}

/// A clip can target any TRS node, including a parent outside the palette.
#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    /// Optional label.
    pub name: Option<String>,
    /// Tracks in channel order, unique by node and property.
    pub tracks: Vec<Track>,
}

/// One local property over time.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// Target node index.
    pub node: usize,
    /// Strictly increasing, non-negative key times in seconds.
    pub times: Vec<f32>,
    /// How to interpret the samples.
    pub interpolation: Interpolation,
    /// One value per key, or three entries per cubic key.
    pub values: Values,
}

/// Interpolation between successive keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interpolation {
    /// Hold the previous value.
    Step,
    /// Linear for vectors, spherical for rotations.
    Linear,
    /// Each key stores incoming derivative, value and outgoing derivative, in that order.
    CubicSpline,
}

/// Local samples. Cubic derivatives are per second.
#[derive(Clone, Debug, PartialEq)]
pub enum Values {
    /// Translation in metres.
    Translation(Vec<[f32; 3]>),
    /// Unit quaternions in xyzw order. Derivatives need not have unit length.
    Rotation(Vec<[f32; 4]>),
    /// Signed scale.
    Scale(Vec<[f32; 3]>),
}

pub(super) fn label(name: Option<&str>, budget: &mut usize) -> Result<Option<String>, Stage> {
    if let Some(s) = name {
        charge::<u8>(budget, s.len())?;
    }
    Ok(name.map(str::to_owned))
}

pub(super) fn charge<T>(left: &mut usize, n: usize) -> Result<(), Stage> {
    *left = left
        .checked_sub(n.checked_mul(size_of::<T>()).ok_or(V)?)
        .ok_or(V)?;
    Ok(())
}

// gltf-json 1.4 checks sampler references but skips channel targets.
pub(super) fn validate(root: &gltf::json::Root) -> Result<(), Stage> {
    use gltf::json::validation::Checked;
    for node in &root.nodes {
        if node.matrix.is_some()
            && (node.rotation.is_some() || node.scale.is_some() || node.translation.is_some())
            || node
                .skin
                .is_some_and(|s| node.mesh.is_none() || s.value() >= root.skins.len())
        {
            return Err(V);
        }
    }
    for skin in &root.skins {
        if skin.joints.iter().any(|j| j.value() >= root.nodes.len())
            || skin.skeleton.is_some_and(|j| j.value() >= root.nodes.len())
            || skin
                .inverse_bind_matrices
                .is_some_and(|i| i.value() >= root.accessors.len())
        {
            return Err(V);
        }
    }
    for a in &root.animations {
        if a.channels.is_empty()
            || a.samplers.iter().any(|s| {
                s.input.value() >= root.accessors.len()
                    || s.output.value() >= root.accessors.len()
                    || !matches!(s.interpolation, Checked::Valid(_))
            })
        {
            return Err(V);
        }
        for ch in &a.channels {
            if ch.sampler.value() >= a.samplers.len()
                || !matches!(ch.target.path, Checked::Valid(_))
                || root
                    .nodes
                    .get(ch.target.node.value())
                    .ok_or(V)?
                    .matrix
                    .is_some()
            {
                return Err(V);
            }
        }
    }
    Ok(())
}

fn unit(q: &[f32; 4]) -> bool {
    (q.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() <= 0.0002
}

pub(super) fn rest(t: gltf::scene::Transform) -> Result<Option<Trs>, Stage> {
    if !t.clone().matrix().iter().flatten().all(|v| v.is_finite()) {
        return Err(V);
    }
    match t {
        gltf::scene::Transform::Matrix { .. } => Ok(None),
        gltf::scene::Transform::Decomposed {
            translation,
            rotation,
            scale,
        } => {
            if !unit(&rotation) {
                return Err(V);
            }
            Ok(Some(Trs {
                translation,
                rotation,
                scale,
            }))
        }
    }
}

fn packed(a: &gltf::Accessor<'_>) -> bool {
    a.view()
        .is_some_and(|v| v.stride().is_none() && v.offset().is_multiple_of(a.data_type().size()))
        && a.offset().is_multiple_of(a.data_type().size())
}

pub(super) fn skins(
    g: &gltf::Gltf,
    buffers: &[&[u8]],
    parents: &[Option<usize>],
    budget: &mut usize,
) -> Result<Vec<Skin>, Stage> {
    const ID: Matrix = [
        [1., 0., 0., 0.],
        [0., 1., 0., 0.],
        [0., 0., 1., 0.],
        [0., 0., 0., 1.],
    ];
    charge::<Skin>(budget, g.skins().len())?;
    let mut result = Vec::new();
    for s in g.skins() {
        let n = s.joints().len();
        if n == 0 {
            return Err(V);
        }
        charge::<Matrix>(budget, n)?;
        charge::<usize>(budget, n)?;
        let skeleton = s.skeleton().map(|x| x.index());
        let mut common = skeleton;
        let mut seen = BTreeSet::new();
        let mut joints = Vec::new();
        for j in s.joints() {
            if !seen.insert(j.index()) {
                return Err(V);
            }
            joints.push(j.index());
            let mut ancestor = j.index();
            while Some(ancestor) != skeleton {
                let Some(parent) = *parents.get(ancestor).ok_or(V)? else {
                    break;
                };
                ancestor = parent;
            }
            if *common.get_or_insert(ancestor) != ancestor {
                return Err(V);
            }
        }
        let inverse_bind_matrices = if let Some(a) = s.inverse_bind_matrices() {
            if a.count() < n
                || a.dimensions() != Mat4
                || a.data_type() != F32
                || a.normalized()
                || !packed(&a)
            {
                return Err(V);
            }
            let reader = s.reader(|b| buffers.get(b.index()).copied());
            let mut matrices = Vec::new();
            for m in reader.read_inverse_bind_matrices().ok_or(V)?.take(n) {
                let [[_, _, _, x], [_, _, _, y], [_, _, _, z], [_, _, _, w]] = m;
                if [x, y, z, w] != [0., 0., 0., 1.] || !m.iter().flatten().all(|v| v.is_finite()) {
                    return Err(V);
                }
                matrices.push(m);
            }
            matrices
        } else {
            vec![ID; n]
        };
        result.push(Skin {
            name: label(s.name(), budget)?,
            skeleton,
            joints,
            inverse_bind_matrices,
        });
    }
    Ok(result)
}

// A mesh can be instanced with different palettes. Scan each vertex only once.
pub(super) fn bindings(
    nodes: &[Node],
    skins: &[Skin],
    meshes: &[Vec<MeshData>],
) -> Result<(), Stage> {
    let mut limits = vec![usize::MAX; meshes.len()];
    for node in nodes {
        if let Some(i) = node.skin {
            let limit = limits.get_mut(node.mesh.ok_or(V)?).ok_or(V)?;
            *limit = (*limit).min(skins.get(i).ok_or(V)?.joints.len());
        }
    }
    for (mesh, limit) in meshes.iter().zip(limits) {
        for p in mesh {
            if limit != usize::MAX
                && (p.joints.is_empty()
                    || p.joints.iter().flatten().any(|&j| usize::from(j) >= limit))
            {
                return Err(V);
            }
        }
    }
    Ok(())
}

pub(super) fn clips(
    g: &gltf::Gltf,
    buffers: &[&[u8]],
    budget: &mut usize,
) -> Result<Vec<Animation>, Stage> {
    use gltf::animation::Interpolation as Mode;
    charge::<Animation>(budget, g.animations().len())?;
    let mut result = Vec::new();
    for a in g.animations() {
        charge::<Track>(budget, a.channels().count())?;
        let mut seen = BTreeSet::new();
        let mut tracks = Vec::new();
        for ch in a.channels() {
            let node = ch.target().node().index();
            let property = ch.target().property();
            if !seen.insert((node, property as u8)) {
                return Err(V);
            }
            let sampler = ch.sampler();
            let input = sampler.input();
            let output = sampler.output();
            let interpolation = match sampler.interpolation() {
                Mode::Step => Interpolation::Step,
                Mode::Linear => Interpolation::Linear,
                Mode::CubicSpline => Interpolation::CubicSpline,
            };
            let cubic = interpolation == Interpolation::CubicSpline;
            let count = input
                .count()
                .checked_mul(if cubic { 3 } else { 1 })
                .ok_or(V)?;
            if input.dimensions() != Scalar
                || input.data_type() != F32
                || input.normalized()
                || !packed(&input)
                || !packed(&output)
                || output.count() != count
                || cubic && input.count() < 2
            {
                return Err(V);
            }
            charge::<f32>(budget, input.count())?;
            match (
                property,
                output.dimensions(),
                output.data_type(),
                output.normalized(),
            ) {
                (Property::Translation | Property::Scale, Vec3, F32, false) => {
                    charge::<[f32; 3]>(budget, count)?
                }
                (Property::Rotation, Vec4, F32, false)
                | (Property::Rotation, Vec4, I8 | U8 | I16 | U16, true) => {
                    charge::<[f32; 4]>(budget, count)?
                }
                _ => return Err(V),
            }
            let reader = ch.reader(|b| buffers.get(b.index()).copied());
            let mut times = Vec::new();
            for t in reader.read_inputs().ok_or(V)? {
                if !t.is_finite() || t < 0. || times.last().is_some_and(|&prev| prev >= t) {
                    return Err(V);
                }
                times.push(t);
            }
            let values = match reader.read_outputs().ok_or(V)? {
                ReadOutputs::Translations(v) => Values::Translation(v.collect()),
                ReadOutputs::Scales(v) => Values::Scale(v.collect()),
                ReadOutputs::Rotations(v) => Values::Rotation(v.into_f32().collect()),
                ReadOutputs::MorphTargetWeights(_) => return Err(V),
            };
            let valid = match &values {
                Values::Translation(v) | Values::Scale(v) => {
                    v.iter().flatten().all(|x| x.is_finite())
                }
                Values::Rotation(v) => v.iter().enumerate().all(|(i, q)| {
                    q.iter().all(|x| x.is_finite()) && ((cubic && i % 3 != 1) || unit(q))
                }),
            };
            if !valid {
                return Err(V);
            }
            tracks.push(Track {
                node,
                times,
                interpolation,
                values,
            });
        }
        result.push(Animation {
            name: label(a.name(), budget)?,
            tracks,
        });
    }
    Ok(result)
}
