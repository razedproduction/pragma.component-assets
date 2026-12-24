//! Automatic levels of detail: coarser versions of an indexed triangle mesh, each with its own
//! vertices and an estimate of how far it is from the original (DECISIONS #15 to #18).
//!
//! No I/O and no threads: an importer, a tool or a game calls [`build_lods`] on plain mesh data,
//! on whatever thread it likes. The same input and settings give the same bytes everywhere.
//!
//! ```
//! use pragma_assets_mesh::{LodSettings, MeshLimits, PartRef, build_lods, lod_sizes};
//!
//! // A gently curved sheet of 32 by 32 squares.
//! let side = 33u16;
//! let height = |x: u16, y: u16| f32::from(x) * f32::from(y) * 0.002;
//! let positions: Vec<[f32; 3]> = (0..side)
//!     .flat_map(|y| (0..side).map(move |x| [f32::from(x), f32::from(y), height(x, y)]))
//!     .collect();
//! let mut indices = vec![];
//! for y in 0..u32::from(side - 1) {
//!     for x in 0..u32::from(side - 1) {
//!         let a = y * u32::from(side) + x;
//!         let b = a + u32::from(side);
//!         indices.extend([a, a + 1, b, a + 1, b + 1, b]);
//!     }
//! }
//! let sheet = PartRef { positions: &positions, indices: &indices, ..Default::default() };
//!
//! let chain = build_lods(&[sheet], &LodSettings::default(), &MeshLimits::default(), &|| false)?;
//! let mut triangles = chain.triangles;
//! for level in &chain.levels {
//!     assert!(level.triangles < triangles);
//!     triangles = level.triangles;
//! }
//!
//! // Each level may replace the original while the object is smaller than this on screen.
//! let sizes = lod_sizes(&chain.errors(), chain.radius, 1.0).ok_or("no size")?;
//! assert_eq!(sizes.len(), chain.levels.len());
//! assert!(sizes.windows(2).all(|pair| pair[1] < pair[0]));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # What it keeps
//!
//! A level is made by moving vertices onto a neighbour, one edge after the other, the least
//! harmful first. All that is left are corners of the original, so bounds never grow, and
//! normals, tangents, joints and weights are values the author wrote. Open borders shrink only
//! along themselves. Texture seams and hard edges move as a whole. All parts of one call are
//! simplified as one surface, so parts that touch in equal positions still touch in every level.
//!
//! # Limits
//!
//! - Only bitwise equal positions are the same place. Parts that nearly touch are simplified as
//!   two open borders and may show a gap of up to twice the error.
//! - Separate pieces are never joined and never vanish, and a vertex on an edge of three or
//!   more triangles never moves. A surface modelled as two coincident layers therefore stays.
//! - Levels of different parts belong together: draw every part at the same level.
//! - The error is measured on the mesh as given, not in the poses of a skin.
#![forbid(unsafe_code)]

mod chain;
mod collapse;
mod math;
mod quadric;
mod size;
mod surface;

pub use chain::build_lods;
pub use size::lod_sizes;

use std::fmt;

/// Changes whenever equal input and settings may give other levels, for caches and identities.
pub const ALGORITHM_VERSION: u32 = 1;

/// The most levels [`LodSettings::levels`] may ask for.
pub const MAX_LEVELS: u8 = 7;

/// A triangle list to simplify, borrowed. Optional attributes are empty when absent, otherwise
/// as long as `positions`.
///
/// ```
/// use pragma_assets_mesh::PartRef;
///
/// let triangle = PartRef {
///     positions: &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
///     indices: &[0, 1, 2],
///     ..Default::default()
/// };
/// assert!(triangle.normals.is_empty());
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartRef<'a> {
    /// Positions.
    pub positions: &'a [[f32; 3]],
    /// Normals, compared by direction.
    pub normals: &'a [[f32; 3]],
    /// Tangents; carried along with the normal, not compared.
    pub tangents: &'a [[f32; 4]],
    /// Texture coordinates.
    pub uv: &'a [[f32; 2]],
    /// Colors.
    pub colors: &'a [[f32; 4]],
    /// Joints of the skin, numbered alike in all parts. Given together with `weights`.
    pub joints: &'a [[u16; 4]],
    /// Weights of the joints. They belong to the position: vertices that share a place move alike.
    pub weights: &'a [[f32; 4]],
    /// Triangle list.
    pub indices: &'a [u32],
}

impl PartRef<'_> {
    /// Bytes of all attributes and indices, as counted against [`MeshLimits::max_level_bytes`].
    pub fn bytes(&self) -> usize {
        let vertices = self
            .positions
            .len()
            .saturating_mul(chain::vertex_bytes(self));
        vertices.saturating_add(self.indices.len().saturating_mul(4))
    }
}

/// A triangle list of a [`Level`]: attributes as in the [`PartRef`] it was made from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    /// Positions.
    pub positions: Vec<[f32; 3]>,
    /// Normals.
    pub normals: Vec<[f32; 3]>,
    /// Tangents.
    pub tangents: Vec<[f32; 4]>,
    /// Texture coordinates.
    pub uv: Vec<[f32; 2]>,
    /// Colors.
    pub colors: Vec<[f32; 4]>,
    /// Joints of the skin.
    pub joints: Vec<[u16; 4]>,
    /// Weights of the joints.
    pub weights: Vec<[f32; 4]>,
    /// Triangle list, every index below `positions.len()`.
    pub indices: Vec<u32>,
}

impl Part {
    /// The same data, borrowed.
    pub fn as_ref(&self) -> PartRef<'_> {
        PartRef {
            positions: &self.positions,
            normals: &self.normals,
            tangents: &self.tangents,
            uv: &self.uv,
            colors: &self.colors,
            joints: &self.joints,
            weights: &self.weights,
            indices: &self.indices,
        }
    }
}

/// What a chain of levels should be.
///
/// ```
/// use pragma_assets_mesh::LodSettings;
///
/// let two = LodSettings { levels: 2, ..Default::default() };
/// assert!(two.is_valid());
/// assert!(!LodSettings { ratio: 1.0, ..two }.is_valid());
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodSettings {
    /// The most levels to make, 1 to [`MAX_LEVELS`]. Default 4.
    pub levels: u8,
    /// Triangles of a level as a fraction of the level before, above 0 and below 1.
    /// Default 0.25.
    pub ratio: f32,
    /// The largest [`Level::error`], as a fraction of the diagonal of the mesh's bounding box,
    /// above 0 and at most 1. Default 0.05: the last level begins at 20 pixels or more.
    pub max_error: f32,
}

impl Default for LodSettings {
    fn default() -> Self {
        Self {
            levels: 4,
            ratio: 0.25,
            max_error: 0.05,
        }
    }
}

impl LodSettings {
    /// Whether every field is within its documented range.
    pub fn is_valid(&self) -> bool {
        (1..=MAX_LEVELS).contains(&self.levels)
            && self.ratio > 0.0
            && self.ratio < 1.0
            && self.max_error > 0.0
            && self.max_error <= 1.0
    }
}

/// Bounds on one call of [`build_lods`], checked before allocating.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshLimits {
    /// Vertices of the input. Default 1 M.
    pub max_vertices: usize,
    /// Triangles of the input. Default 1 M.
    pub max_triangles: usize,
    /// Vertices of all levels together. Default 1 M.
    pub max_level_vertices: usize,
    /// Triangles of all levels together. Default 1 M.
    pub max_level_triangles: usize,
    /// Bytes of all levels together. Default 128 MiB.
    pub max_level_bytes: usize,
    /// Temporary memory in bytes, estimated from the counts. Default 512 MiB, enough for a
    /// million triangles with normals and texture coordinates.
    pub max_working_bytes: usize,
}

impl Default for MeshLimits {
    fn default() -> Self {
        Self {
            max_vertices: 1_000_000,
            max_triangles: 1_000_000,
            max_level_vertices: 1_000_000,
            max_level_triangles: 1_000_000,
            max_level_bytes: 128 << 20,
            max_working_bytes: 512 << 20,
        }
    }
}

/// A coarser version of the whole input.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    /// One for each input part, in the same order. A part that had triangles keeps at least one.
    /// A part with as many triangles as in the level before is equal to it.
    pub parts: Vec<Part>,
    /// Triangles of all parts.
    pub triangles: usize,
    /// How far the level is from the original, estimated, in the units of the positions. Never
    /// smaller than that of the level before.
    ///
    /// It is the larger of two numbers: the greatest distance from the vertices and edge middles
    /// of the original to the level, and the greatest average deviation of normals, texture
    /// coordinates, colors and weights, expressed as a distance (DECISIONS #17).
    pub error: f32,
}

/// Why a chain has no further levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Stop {
    /// All levels asked for were made.
    Complete,
    /// The next level would have exceeded [`LodSettings::max_error`].
    Error,
    /// Too little could be taken away without changing the topology or turning a triangle.
    Shape,
    /// The next level would have exceeded [`MeshLimits`], or the bound on work.
    Limit,
}

/// The result of [`build_lods`].
#[derive(Clone, Debug, PartialEq)]
pub struct LodChain {
    /// From fine to coarse, without the original. Empty when nothing useful could be made.
    pub levels: Vec<Level>,
    /// Triangles of the input.
    pub triangles: usize,
    /// Radius of the sphere around the bounding box of all positions the triangles use.
    pub radius: f32,
    /// Why there are no more levels.
    pub stop: Stop,
}

impl LodChain {
    /// The error of each level, for [`lod_sizes`].
    pub fn errors(&self) -> Vec<f32> {
        self.levels.iter().map(|level| level.error).collect()
    }
}

/// Input that [`build_lods`] refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MeshError {
    /// A field of [`LodSettings`] is out of its range.
    Settings,
    /// An attribute of this part is neither empty nor as long as its positions, or it has
    /// joints without weights.
    Attributes {
        /// Which part.
        part: usize,
    },
    /// The indices of this part are not whole triangles, or one is out of range.
    Indices {
        /// Which part.
        part: usize,
    },
    /// This part has a value that is NaN or infinite.
    NotFinite {
        /// Which part.
        part: usize,
    },
    /// The input exceeds [`MeshLimits`].
    Limit,
    /// The caller asked to stop.
    Cancelled,
}

impl fmt::Display for MeshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Settings => f.write_str("a setting is out of range"),
            Self::Attributes { part } => write!(f, "part {part} has an attribute of wrong length"),
            Self::Indices { part } => write!(f, "part {part} has invalid indices"),
            Self::NotFinite { part } => write!(f, "part {part} has a value that is not finite"),
            Self::Limit => f.write_str("the mesh exceeds a limit"),
            Self::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for MeshError {}
