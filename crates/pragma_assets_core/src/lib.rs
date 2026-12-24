//! Shared asset contracts: virtual paths, typed errors, per-request limits and the loader
//! interface that the server and the format crates both depend on.
//!
//! ```
//! use pragma_assets_core::{AssetError, Path, Stage};
//!
//! let model = Path::new("/models/./crate.gltf")?;
//! assert_eq!(model.name(), "/models/crate.gltf");
//! assert_eq!(model.extension(), Some("gltf"));
//! assert_eq!(model.sibling("crate.bin")?.name(), "/models/crate.bin");
//! assert_eq!(Path::new("/models/../secret"), Err(Stage::Validate));
//!
//! let error = AssetError::new(model.name(), Stage::Read).with_input(model.sibling("crate.bin")?);
//! assert_eq!(error.to_string(), "read failed for /models/crate.gltf (input /models/crate.bin)");
//! # Ok::<(), Stage>(())
//! ```
#![forbid(unsafe_code)]
use std::{
    any::Any,
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

mod options;
pub use options::{Counters, LoadOptions};

/// Longest accepted virtual name in bytes, and the longest name kept in an [`AssetError`].
pub const MAX_PATH_LEN: usize = 4096;
/// Leading bytes passed to [`Loader::sniff`].
pub const HEADER_LEN: usize = 32;
/// BLAKE3 digest of a request's complete inputs.
pub type ContentHash = [u8; 32];

/// Canonical absolute virtual name such as `/models/crate.gltf` (DECISIONS #4).
///
/// Empty and `.` components are dropped. `..`, OS prefixes (`C:`, `\\`), alternate data
/// streams, reserved Windows device names, control characters, `%` and `#`, and components
/// that end in a dot or a space are rejected, so a valid path names the same file on every
/// platform and cannot leave its mount.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Path(String);

impl Path {
    /// Parse and normalize an absolute virtual name.
    ///
    /// # Errors
    ///
    /// [`Stage::Validate`] when the name is not absolute, starts with `//`, is longer than
    /// [`MAX_PATH_LEN`] or contains a rejected component.
    pub fn new(s: &str) -> Result<Self, Stage> {
        if !s.starts_with('/') || s.starts_with("//") || s.len() > MAX_PATH_LEN {
            return Err(Stage::Validate);
        }
        let mut out = String::with_capacity(s.len());
        for part in s.split('/').filter(|p| !matches!(*p, "" | ".")) {
            if !component(part) {
                return Err(Stage::Validate);
            }
            out.push('/');
            out.push_str(part);
        }
        if out.is_empty() {
            out.push('/')
        }
        Ok(Self(out))
    }

    /// The normalized name.
    pub fn name(&self) -> &str {
        &self.0
    }

    /// The text after the last dot of the last component, as written.
    pub fn extension(&self) -> Option<&str> {
        let (_, file) = self.0.rsplit_once('/')?;
        file.rsplit_once('.').map(|(_, ext)| ext)
    }

    /// Resolve a relative reference against this path's directory, as a decoded glTF URI
    /// or an include is resolved.
    ///
    /// # Errors
    ///
    /// [`Stage::Validate`] for an empty or absolute reference, or one that does not make a
    /// valid path (including any `..`).
    pub fn sibling(&self, s: &str) -> Result<Self, Stage> {
        if s.is_empty() || s.starts_with('/') || s.len() > MAX_PATH_LEN {
            return Err(Stage::Validate);
        }
        let (dir, _) = self.0.rsplit_once('/').ok_or(Stage::Validate)?;
        Self::new(&format!("{dir}/{s}"))
    }
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn component(part: &str) -> bool {
    let base = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    let device = matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ((base.starts_with("COM") || base.starts_with("LPT"))
        && base.chars().count() == 4);
    !(device
        || part.ends_with(['.', ' '])
        || part.contains(['\\', ':', '?', '*', '"', '<', '>', '|', '#', '%'])
        || part.chars().any(char::is_control))
}

/// The phase of a load that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Stage {
    /// A source was missing or could not be read.
    Read,
    /// The bytes are not the format, or no registered loader recognizes them.
    Decode,
    /// An invalid path or type, an ambiguous loader, a schema violation or a limit of
    /// [`ServerConfig`] exceeded.
    Validate,
    /// The server or the executor is at capacity or shut down.
    Busy,
}

impl fmt::Display for Stage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Read => "read",
            Self::Decode => "decode",
            Self::Validate => "validate",
            Self::Busy => "busy",
        })
    }
}

impl std::error::Error for Stage {}

/// A failed request: the requested name, the stage and, when a dependency failed, which
/// input.
///
/// The name is kept as text because a rejected request has no valid [`Path`]; it is
/// truncated to [`MAX_PATH_LEN`] bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetError {
    path: Box<str>,
    input: Option<Path>,
    stage: Stage,
}

impl AssetError {
    /// An error for the requested `path`.
    pub fn new(path: &str, stage: Stage) -> Self {
        let mut end = path.len().min(MAX_PATH_LEN);
        while !path.is_char_boundary(end) {
            end = end.saturating_sub(1);
        }
        Self {
            path: path.get(..end).unwrap_or_default().into(),
            input: None,
            stage,
        }
    }

    /// Attribute the failure to a dependency of the request.
    #[must_use]
    pub fn with_input(mut self, input: Path) -> Self {
        self.input = Some(input);
        self
    }

    /// The requested name.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The dependency that failed, if the failure was not in the requested file itself.
    pub fn input(&self) -> Option<&Path> {
        self.input.as_ref()
    }

    /// The failed phase.
    pub fn stage(&self) -> Stage {
        self.stage
    }
}

impl fmt::Display for AssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} failed for {}", self.stage, self.path)?;
        if let Some(input) = &self.input {
            write!(f, " (input {input})")?;
        }
        Ok(())
    }
}

impl std::error::Error for AssetError {}

/// Limits for untrusted input, checked before allocation (DECISIONS #8), and the server's
/// own bounds.
///
/// Build it with struct update syntax over [`ServerConfig::default`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerConfig {
    /// Largest single source file read, including each dependency. Default 32 MiB.
    pub max_file_bytes: usize,
    /// Total bytes one request may read and decode, sources included. Default 128 MiB.
    pub max_decoded_bytes: usize,
    /// Largest image width or height. Default 8192.
    pub max_image_edge: u32,
    /// Largest image pixel count. Default 16 Mi.
    pub max_image_pixels: u64,
    /// Vertices across all primitives of one request. Default 1 M.
    pub max_vertices: usize,
    /// Indices across all primitives of one request. Default 3 M.
    pub max_indices: usize,
    /// Temporary memory one request may use for work on what it decoded, such as levels of
    /// detail. Default 512 MiB.
    pub max_working_bytes: usize,
    /// Deepest node hierarchy. Default 64.
    pub max_depth: usize,
    /// Most dependencies or references of one file. Default 64.
    pub max_references: usize,
    /// Most distinct assets retained, and most requests pending. Default 1024.
    pub capacity: usize,
    /// Minimum time between two probes of one watched file. Default 100 ms.
    pub watch_interval: Duration,
    /// Most watched files probed per reload poll. Default 16.
    pub max_probes_per_poll: usize,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            max_file_bytes: 32 << 20,
            max_decoded_bytes: 128 << 20,
            max_image_edge: 8192,
            max_image_pixels: 1 << 24,
            max_vertices: 1_000_000,
            max_indices: 3_000_000,
            max_working_bytes: 512 << 20,
            max_depth: 64,
            max_references: 64,
            capacity: 1024,
            watch_interval: Duration::from_millis(100),
            max_probes_per_poll: 16,
        }
    }
}

/// An immutable decoded value as the server stores it.
pub type Value = Arc<dyn Any + Send + Sync>;

/// What a loader sees on the pool: the requested path, the limits and the dependency bytes.
///
/// During [`Loader::decode`] the configuration's `max_decoded_bytes` is the budget left after
/// the source and its dependencies were read. Dependency inputs follow the order that
/// [`Loader::dependencies`] returned.
#[derive(Clone, Copy, Debug)]
pub struct LoadCx<'a> {
    path: &'a Path,
    config: &'a ServerConfig,
    inputs: &'a [Vec<u8>],
    options: Option<&'a dyn LoadOptions>,
    counters: Option<&'a Counters>,
    cancelled: Option<&'a AtomicBool>,
}

impl<'a> LoadCx<'a> {
    /// A context, as the server builds it; also for calling a loader directly in tests and
    /// tools.
    pub fn new(path: &'a Path, config: &'a ServerConfig, inputs: &'a [Vec<u8>]) -> Self {
        Self {
            path,
            config,
            inputs,
            options: None,
            counters: None,
            cancelled: None,
        }
    }

    /// The same with the options of the request.
    #[must_use]
    pub fn with_options(mut self, options: &'a dyn LoadOptions) -> Self {
        self.options = Some(options);
        self
    }

    /// The same with a place for [`count`](Self::count).
    #[must_use]
    pub fn with_counters(mut self, counters: &'a Counters) -> Self {
        self.counters = Some(counters);
        self
    }

    /// The same with a flag that becomes true when nobody waits for the result any more.
    #[must_use]
    pub fn with_cancel(mut self, cancelled: &'a AtomicBool) -> Self {
        self.cancelled = Some(cancelled);
        self
    }

    /// The options of the request, if they are of this type.
    pub fn options<T: LoadOptions>(&self) -> Option<&'a T> {
        let options: &dyn Any = self.options?;
        options.downcast_ref()
    }

    /// Adds to a counter of this load.
    pub fn count(&self, name: &'static str, n: u64) {
        if let Some(counters) = self.counters {
            counters.add(name, n);
        }
    }

    /// Whether the result is not wanted any more. A loader that works for long asks now and then
    /// and returns [`Stage::Busy`].
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.is_some_and(|c| c.load(Ordering::Relaxed))
    }

    /// The requested path; relative references resolve against it.
    pub fn path(&self) -> &'a Path {
        self.path
    }

    /// The limits of this request.
    pub fn config(&self) -> &'a ServerConfig {
        self.config
    }

    /// The bytes of every dependency, in the order the loader requested them.
    pub fn inputs(&self) -> &'a [Vec<u8>] {
        self.inputs
    }
}

/// A file format (DECISIONS #7, #13).
///
/// A load runs in up to two synchronous stages on the pool, separated by asynchronous
/// reads: [`dependencies`](Loader::dependencies) names the files the decode needs, the server
/// reads them on the blocking pool within the limits, then [`decode`](Loader::decode)
/// receives them through [`LoadCx::inputs`]. No stage waits on another job. Failures return
/// a [`Stage`]; the server attaches the requested path and the failing input.
///
/// The server selects a loader among those registered for the requested type: a single
/// loader whose [`sniff`](Loader::sniff) recognizes the header wins; with no recognized
/// header, a single loader listing the extension; anything else is [`Stage::Validate`]
/// (ambiguous) or [`Stage::Decode`] (no loader).
///
/// ```
/// use pragma_assets_core::{LoadCx, Loader, Path, ServerConfig, Stage};
///
/// struct Text;
/// impl Loader for Text {
///     type Output = String;
///     fn extensions(&self) -> &[&str] {
///         &["txt"]
///     }
///     fn decode(&self, bytes: &[u8], cx: &LoadCx<'_>) -> Result<String, Stage> {
///         if bytes.len() > cx.config().max_decoded_bytes {
///             return Err(Stage::Validate);
///         }
///         String::from_utf8(bytes.to_vec()).map_err(|_| Stage::Decode)
///     }
/// }
///
/// let path = Path::new("/notes.txt")?;
/// let config = ServerConfig::default();
/// assert_eq!(Text.decode(b"hi", &LoadCx::new(&path, &config, &[]))?, "hi");
/// # Ok::<(), Stage>(())
/// ```
pub trait Loader: Send + Sync + 'static {
    /// The decoded type, requested as `load::<Output>`.
    type Output: Any + Send + Sync;
    /// Lowercase extensions without the dot.
    fn extensions(&self) -> &[&str];
    /// Whether this loader knows these options and they are valid. The server refuses a request
    /// with options that its loader does not accept.
    fn accepts(&self, _options: &dyn LoadOptions) -> bool {
        false
    }
    /// Recognize the format from up to [`HEADER_LEN`] leading bytes.
    fn sniff(&self, _header: &[u8]) -> bool {
        false
    }
    /// Files the decode needs, in order; at most `max_references`.
    ///
    /// # Errors
    ///
    /// The [`Stage`] of a malformed or over-limit source.
    fn dependencies(&self, _bytes: &[u8], _cx: &LoadCx<'_>) -> Result<Vec<Path>, Stage> {
        Ok(vec![])
    }
    /// Validate and decode.
    ///
    /// # Errors
    ///
    /// [`Stage::Decode`] for malformed bytes, [`Stage::Validate`] for violated limits or
    /// schema rules.
    fn decode(&self, bytes: &[u8], cx: &LoadCx<'_>) -> Result<Self::Output, Stage>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    // Every token with its verdict, decided independently of `component`.
    const TOKENS: &[(&str, bool)] = &[
        ("a", true),
        ("model.gltf", true),
        ("Tex 01.png", true),
        ("con-art", true),
        ("COM10", true),
        ("..", false),
        ("...", false),
        ("x.", false),
        ("x ", false),
        ("CON", false),
        ("nul.txt", false),
        ("com1", false),
        ("LPT9.dat", false),
        ("a:b", false),
        ("a\\b", false),
        ("%2e%2e", false),
        ("x#y", false),
        ("tab\t", false),
        ("q?", false),
    ];

    proptest! {
        #[test]
        fn normalization_matches_oracle(
            picks in prop::collection::vec(prop::option::of(0..TOKENS.len()), 0..10),
        ) {
            // None stands for an empty or `.` component, which normalization drops.
            let mut name = String::new();
            let mut expected = String::new();
            let mut valid = true;
            for (i, pick) in picks.iter().enumerate() {
                name.push('/');
                match pick {
                    Some(t) => {
                        let (token, ok) = TOKENS[*t];
                        name.push_str(token);
                        valid &= ok;
                        expected.push('/');
                        expected.push_str(token);
                    }
                    None if i % 2 == 0 => name.push('.'),
                    None => {}
                }
            }
            if name.is_empty() {
                name.push('/');
            }
            if expected.is_empty() {
                expected.push('/');
            }
            let valid = valid && !name.starts_with("//");
            match Path::new(&name) {
                Ok(p) => {
                    prop_assert!(valid, "{name} accepted");
                    prop_assert_eq!(p.name(), expected.as_str());
                    prop_assert_eq!(Path::new(p.name()), Ok(p.clone()));
                }
                Err(stage) => {
                    prop_assert!(!valid, "{name} rejected");
                    prop_assert_eq!(stage, Stage::Validate);
                }
            }
        }

        #[test]
        fn arbitrary_names_never_escape(name in "/[a-z./\\\\:%]{0,24}") {
            if let Ok(p) = Path::new(&name) {
                prop_assert!(p.name().starts_with('/'));
                prop_assert!(!p.name().split('/').any(|c| c == ".." || c == "."));
            }
        }
    }

    #[test]
    fn errors_truncate_on_char_boundaries() {
        let long = "/é".repeat(MAX_PATH_LEN);
        let error = AssetError::new(&long, Stage::Validate);
        assert!(error.path().len() <= MAX_PATH_LEN);
        assert!(long.starts_with(error.path()));
        assert_eq!(error.input(), None);
    }

    #[test]
    fn extensions() {
        let ext = |s| Path::new(s).unwrap().extension().map(str::to_owned);
        assert_eq!(ext("/a/b.tar.GZ"), Some("GZ".into()));
        assert_eq!(ext("/a.d/b"), None);
        assert_eq!(ext("/"), None);
    }
}
