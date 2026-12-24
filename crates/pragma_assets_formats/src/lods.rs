//! Automatic levels of detail as an option of [`Gltf`] (DECISIONS #15, #19, #20).

use crate::{Gltf, GltfScene, MeshData};
use pragma_assets_core::{LoadCx, LoadOptions, Stage};
use pragma_assets_mesh::{
    ALGORITHM_VERSION, LodSettings, MeshError, MeshLimits, Part, PartRef, build_lods, lod_sizes,
};
use std::time::Instant;

/// Whether loading a model with [`Gltf`] also makes coarser levels of its meshes, into
/// [`GltfScene::lods`].
///
/// Every mesh is simplified with all its primitives as one surface. A mesh that gets no levels
/// is loaded all the same, and [`MeshLods::end`] says why. A file that uses `MSFT_lod` has levels
/// made by its author, and gets no automatic ones.
///
/// The levels count against what the model leaves of the vertex, index and byte limits of the
/// [`ServerConfig`](pragma_assets_core::ServerConfig), mesh by mesh in document order.
///
/// The loader counts:
///
/// | Name | Meaning |
/// |---|---|
/// | `lods.levels` | levels made |
/// | `lods.meshes` | meshes that got levels |
/// | `lods.skipped.small` | meshes at or below the number of triangles |
/// | `lods.skipped.authored` | meshes of a file with levels of its own |
/// | `lods.skipped.shape` | meshes that cannot be simplified within the settings |
/// | `lods.skipped.limit` | meshes for which a limit left no room |
/// | `lods.time_us` | time spent, in microseconds |
///
/// ```
/// use pragma_assets_core::LoadOptions;
/// use pragma_assets_formats::{LodImport, LodSettings};
///
/// let settings = LodSettings { levels: 3, ..Default::default() };
/// let large_only = LodImport::Above { triangles: 2_000, settings };
/// assert_ne!(large_only.identity(), LodImport::On(settings).identity());
/// // Off is the same as no options at all.
/// assert_eq!(LodImport::default(), LodImport::Off);
/// assert!(LodImport::Off.identity().is_empty());
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum LodImport {
    /// No levels.
    #[default]
    Off,
    /// Levels for every mesh.
    On(LodSettings),
    /// Levels for every mesh with more than this many triangles in all its primitives.
    Above {
        /// The number of triangles.
        triangles: usize,
        /// How to make the levels.
        settings: LodSettings,
    },
}

impl LodImport {
    /// The threshold and settings, unless off.
    fn active(&self) -> Option<(usize, LodSettings)> {
        match *self {
            Self::Off => None,
            Self::On(settings) => Some((0, settings)),
            Self::Above {
                triangles,
                settings,
            } => Some((triangles, settings)),
        }
    }

    pub(crate) fn is_valid(&self) -> bool {
        self.active().is_none_or(|(_, s)| s.is_valid())
    }
}

impl LoadOptions for LodImport {
    fn identity(&self) -> Vec<u8> {
        let Some((above, settings)) = self.active() else {
            return vec![];
        };
        // Named, so that a new setting cannot be forgotten here.
        let LodSettings {
            levels,
            ratio,
            max_error,
        } = settings;
        let mut out = b"lods".to_vec();
        out.extend(ALGORITHM_VERSION.to_le_bytes());
        out.extend((above as u64).to_le_bytes());
        out.push(levels);
        out.extend(ratio.to_le_bytes());
        out.extend(max_error.to_le_bytes());
        out
    }
}

/// Why a mesh has no further levels, or none at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LodEnd {
    /// All levels asked for were made.
    Complete,
    /// The next level would have exceeded [`LodSettings::max_error`].
    Error,
    /// The shape allows no level with notably fewer triangles.
    Shape,
    /// There was no room for the next level within the limits.
    Limit,
    /// The mesh has too few triangles for [`LodImport::Above`].
    Small,
    /// The file has levels made by its author (`MSFT_lod`), which this loader does not read yet.
    Authored,
}

/// A coarser version of a whole mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshLod {
    /// One for each primitive of the mesh, in the same order and with the same material. One
    /// with as many triangles as in the level before is equal to it.
    pub primitives: Vec<MeshData>,
    /// Triangles of all primitives.
    pub triangles: usize,
    /// How far the level is from the original, in the units of the positions. See
    /// [`Level::error`](pragma_assets_mesh::Level::error).
    pub error: f32,
}

/// The levels of one mesh of [`GltfScene::meshes`].
#[derive(Clone, Debug, PartialEq)]
pub struct MeshLods {
    /// From fine to coarse, without the original.
    pub levels: Vec<MeshLod>,
    /// Why there are no more.
    pub end: LodEnd,
}

impl MeshLods {
    /// The levels of one primitive, each with the size in pixels below which to draw it: the
    /// diameter on screen of the sphere around the bounding box of `original`, the primitive at
    /// full detail. Below that size the level differs by less than `pixels`.
    ///
    /// For a renderer that draws every primitive as an object of its own. Levels without fewer
    /// triangles than the one before are left out: they are equal to it. All primitives of a
    /// mesh change level at the same scale on screen, so they touch as they did, except while the
    /// renderer's distances to their centres fall on both sides of a change: then the gap is of
    /// the order of `pixels`.
    ///
    /// Empty if there is no such primitive or `pixels` is not positive and finite.
    pub fn primitive(
        &self,
        index: usize,
        original: &MeshData,
        pixels: f32,
    ) -> Vec<(f32, &MeshData)> {
        let errors: Vec<f32> = self.levels.iter().map(|l| l.error).collect();
        let sizes = lod_sizes(&errors, radius(&original.positions), pixels).unwrap_or_default();
        let mut before = original.indices.len();
        let mut out = vec![];
        for (size, level) in sizes.into_iter().zip(&self.levels) {
            if let Some(data) = level.primitives.get(index)
                && data.indices.len() < before
            {
                before = data.indices.len();
                out.push((size, data));
            }
        }
        out
    }
}

/// Half the diagonal of the bounding box.
fn radius(positions: &[[f32; 3]]) -> f32 {
    let mut square = 0.0;
    for axis in 0..3 {
        let values = || positions.iter().filter_map(|p| p.get(axis)).copied();
        let min = values().fold(f32::INFINITY, f32::min);
        let max = values().fold(f32::NEG_INFINITY, f32::max);
        let side = f64::from(max) - f64::from(min);
        square += side * side;
    }
    (square.sqrt() * 0.5) as f32
}

impl<'a> From<&'a MeshData> for PartRef<'a> {
    fn from(mesh: &'a MeshData) -> Self {
        // Joints and weights belong here as soon as `MeshData` has them.
        PartRef {
            positions: &mesh.positions,
            normals: &mesh.normals,
            tangents: &mesh.tangents,
            uv: &mesh.uv,
            colors: &mesh.colors,
            indices: &mesh.indices,
            ..PartRef::default()
        }
    }
}

fn mesh_data(part: Part, material: Option<usize>) -> MeshData {
    MeshData {
        positions: part.positions,
        normals: part.normals,
        tangents: part.tangents,
        uv: part.uv,
        colors: part.colors,
        indices: part.indices,
        material,
    }
}

/// What the model left of the limits of its request.
pub(crate) struct Left {
    pub vertices: usize,
    pub indices: usize,
    pub bytes: usize,
}

/// Fills [`GltfScene::lods`] as the options of the request say. `authored` tells that the file
/// has levels of its own. Reading them belongs here: they win over automatic ones.
pub(crate) fn add_lods(
    scene: &mut GltfScene,
    authored: bool,
    left: Left,
    cx: &LoadCx<'_>,
) -> Result<(), Stage> {
    let Some((above, settings)) = cx.options::<LodImport>().and_then(LodImport::active) else {
        return Ok(());
    };
    let start = Instant::now();
    let config = cx.config();
    let mut limits = MeshLimits {
        max_vertices: config.max_vertices,
        max_triangles: config.max_indices.div_euclid(3),
        max_level_vertices: left.vertices,
        max_level_triangles: left.indices.div_euclid(3),
        max_level_bytes: left.bytes,
        max_working_bytes: config.max_working_bytes,
    };
    for mesh in &scene.meshes {
        let triangles = mesh.iter().fold(0usize, |sum, p| {
            sum.saturating_add(p.indices.len().div_euclid(3))
        });
        let lods = if authored {
            none(LodEnd::Authored)
        } else if triangles <= above {
            none(LodEnd::Small)
        } else {
            simplify(mesh, &settings, &mut limits, cx)?
        };
        cx.count("lods.levels", lods.levels.len() as u64);
        let outcome = match lods.end {
            _ if !lods.levels.is_empty() => "lods.meshes",
            LodEnd::Small => "lods.skipped.small",
            LodEnd::Authored => "lods.skipped.authored",
            LodEnd::Limit => "lods.skipped.limit",
            LodEnd::Complete | LodEnd::Error | LodEnd::Shape => "lods.skipped.shape",
        };
        cx.count(outcome, 1);
        scene.lods.push(lods);
    }
    let time = u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX);
    cx.count("lods.time_us", time);
    Ok(())
}

fn none(end: LodEnd) -> MeshLods {
    MeshLods {
        levels: vec![],
        end,
    }
}

fn simplify(
    mesh: &[MeshData],
    settings: &LodSettings,
    limits: &mut MeshLimits,
    cx: &LoadCx<'_>,
) -> Result<MeshLods, Stage> {
    let parts: Vec<PartRef<'_>> = mesh.iter().map(PartRef::from).collect();
    let chain = match build_lods(&parts, settings, limits, &|| cx.is_cancelled()) {
        Ok(chain) => chain,
        Err(MeshError::Limit) => return Ok(none(LodEnd::Limit)),
        Err(MeshError::Cancelled) => return Err(Stage::Busy),
        Err(_) => return Err(Stage::Validate),
    };
    let end = match chain.stop {
        pragma_assets_mesh::Stop::Complete => LodEnd::Complete,
        pragma_assets_mesh::Stop::Error => LodEnd::Error,
        pragma_assets_mesh::Stop::Shape => LodEnd::Shape,
        _ => LodEnd::Limit,
    };
    let mut levels = vec![];
    for level in chain.levels {
        for part in &level.parts {
            let take = |left: &mut usize, n: usize| *left = left.saturating_sub(n);
            take(&mut limits.max_level_vertices, part.positions.len());
            take(
                &mut limits.max_level_triangles,
                part.indices.len().div_euclid(3),
            );
            take(&mut limits.max_level_bytes, part.as_ref().bytes());
        }
        levels.push(MeshLod {
            primitives: level
                .parts
                .into_iter()
                .zip(mesh)
                .map(|(part, original)| mesh_data(part, original.material))
                .collect(),
            triangles: level.triangles,
            error: level.error,
        });
    }
    Ok(MeshLods { levels, end })
}

impl Gltf {
    pub(crate) fn knows(options: &dyn LoadOptions) -> bool {
        let options: &dyn std::any::Any = options;
        options.downcast_ref().is_some_and(LodImport::is_valid)
    }
}
