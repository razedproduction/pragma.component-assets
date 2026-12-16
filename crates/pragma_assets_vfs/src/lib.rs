//! The virtual file system: sources mounted with priorities, read on the executor's blocking
//! pool (DECISIONS #3, #4).
//!
//! ```
//! use pragma_assets_core::Path;
//! use pragma_assets_vfs::{MemorySource, Vfs};
//! use pragma_core::{jobs::{PoolConfig, ThreadPool}, tasks::{AsyncConfig, Executor}};
//!
//! let pool = ThreadPool::new(PoolConfig::default().with_workers(1))?;
//! let executor = Executor::new(&pool, AsyncConfig::default())?;
//! let base = Path::new("/readme.txt")?;
//! let mut vfs = Vfs::default();
//! vfs.mount(0, MemorySource::from_iter([(base.clone(), b"base".to_vec())]));
//! vfs.mount(10, MemorySource::from_iter([(base.clone(), b"patch".to_vec())]));
//! assert_eq!(vfs.read(&executor, base, 64).wait()??, b"patch");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]
use pragma_assets_core::{Path, Stage};
use pragma_core::tasks::{AsyncHandle, Executor};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::PathBuf,
    sync::Arc,
    time::SystemTime,
};

/// Most names one listing returns.
pub const MAX_LIST: usize = 65536;

/// What the watcher compares between probes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// Length in bytes.
    pub len: u64,
    /// Modification time, if the source has one.
    pub modified: Option<SystemTime>,
}

/// Blocking operations of one mount. Return [`io::ErrorKind::NotFound`] only for absence:
/// that alone lets a lower-priority mount answer.
pub trait Source: Send + Sync {
    /// Probe a file.
    ///
    /// # Errors
    ///
    /// `NotFound` when absent, anything else when present but unusable.
    fn metadata(&self, path: &Path) -> io::Result<Stamp>;
    /// Read the whole file if it has at most `limit` bytes.
    ///
    /// # Errors
    ///
    /// `NotFound` when absent, `InvalidData` when longer than `limit`.
    fn read(&self, path: &Path, limit: usize) -> io::Result<Vec<u8>>;
    /// Names of the direct children of a directory.
    ///
    /// # Errors
    ///
    /// `NotFound` when absent.
    fn list(&self, path: &Path) -> io::Result<Vec<String>>;
}

/// An immutable in-memory project for tests and tools.
#[derive(Clone, Debug, Default)]
pub struct MemorySource {
    files: BTreeMap<Path, Vec<u8>>,
}

impl MemorySource {
    /// An empty source.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add or replace a file, returning the previous contents.
    pub fn insert(&mut self, path: Path, bytes: Vec<u8>) -> Option<Vec<u8>> {
        self.files.insert(path, bytes)
    }
}

impl FromIterator<(Path, Vec<u8>)> for MemorySource {
    fn from_iter<I: IntoIterator<Item = (Path, Vec<u8>)>>(iter: I) -> Self {
        Self {
            files: iter.into_iter().collect(),
        }
    }
}

impl Source for MemorySource {
    fn metadata(&self, path: &Path) -> io::Result<Stamp> {
        let bytes = self.files.get(path).ok_or(io::ErrorKind::NotFound)?;
        Ok(Stamp {
            len: bytes.len() as u64,
            modified: None,
        })
    }

    fn read(&self, path: &Path, limit: usize) -> io::Result<Vec<u8>> {
        let bytes = self.files.get(path).ok_or(io::ErrorKind::NotFound)?;
        if bytes.len() > limit {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(bytes.clone())
    }

    fn list(&self, path: &Path) -> io::Result<Vec<String>> {
        let prefix = format!("{}/", path.name().trim_end_matches('/'));
        let names: BTreeSet<_> = self
            .files
            .keys()
            .filter_map(|k| k.name().strip_prefix(&prefix)?.split('/').next())
            .take(MAX_LIST)
            .collect();
        if names.is_empty() {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(names.into_iter().map(str::to_owned).collect())
    }
}

/// A project directory on disk.
///
/// Every access canonicalizes the root and the target and refuses a target outside the root,
/// so symbolic links and junctions that lead out of the project are rejected. Containment is
/// checked when a file is opened: the host must not replace directories inside the root while
/// it is mounted (DECISIONS #13).
#[derive(Clone, Debug)]
pub struct DirectorySource {
    root: PathBuf,
}

impl DirectorySource {
    /// Mount `root`. It is resolved on every access, so it may be created later.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The directory as given.
    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    fn resolve(&self, path: &Path) -> io::Result<PathBuf> {
        let root = self.root.canonicalize()?;
        let target = root
            .join(path.name().trim_start_matches('/'))
            .canonicalize()?;
        if !target.starts_with(&root) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(target)
    }
}

impl Source for DirectorySource {
    fn metadata(&self, path: &Path) -> io::Result<Stamp> {
        let m = fs::metadata(self.resolve(path)?)?;
        if !m.is_file() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Stamp {
            len: m.len(),
            modified: m.modified().ok(),
        })
    }

    fn read(&self, path: &Path, limit: usize) -> io::Result<Vec<u8>> {
        let mut bytes = vec![];
        fs::File::open(self.resolve(path)?)?
            .take((limit as u64).saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(bytes)
    }

    fn list(&self, path: &Path) -> io::Result<Vec<String>> {
        fs::read_dir(self.resolve(path)?)?
            .take(MAX_LIST.saturating_add(1))
            .map(|e| {
                e?.file_name()
                    .into_string()
                    .map_err(|_| io::ErrorKind::InvalidData.into())
            })
            .collect()
    }
}

#[derive(Clone)]
struct Mount {
    priority: i32,
    source: Arc<dyn Source>,
}

/// Mounts at the virtual root, consulted in descending priority; ties keep registration
/// order. Cloning shares the sources.
#[derive(Clone, Default)]
pub struct Vfs {
    mounts: Vec<Mount>,
}

impl std::fmt::Debug for Vfs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vfs")
            .field("mounts", &self.mounts.len())
            .finish()
    }
}

impl Vfs {
    /// Add a source. A higher priority overlays a lower one; earlier mounts win ties.
    pub fn mount(&mut self, priority: i32, source: impl Source + 'static) {
        self.mounts.push(Mount {
            priority,
            source: Arc::new(source),
        });
        self.mounts.sort_by_key(|m| std::cmp::Reverse(m.priority))
    }

    fn first<T>(&self, f: impl Fn(&dyn Source) -> io::Result<T>) -> Result<T, Stage> {
        for m in &self.mounts {
            match f(m.source.as_ref()) {
                Ok(t) => return Ok(t),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(_) => return Err(Stage::Read),
            }
        }
        Err(Stage::Read)
    }

    /// Read the visible file on the blocking pool if it has at most `limit` bytes.
    ///
    /// The outer error means the executor dropped the job. The inner one is
    /// [`Stage::Validate`] for a file over the limit, [`Stage::Read`] otherwise.
    pub fn read(
        &self,
        e: &Executor,
        path: Path,
        limit: usize,
    ) -> AsyncHandle<Result<Vec<u8>, Stage>> {
        let v = self.clone();
        e.unblock(move || {
            if v.first(|s| s.metadata(&path))?.len > limit as u64 {
                return Err(Stage::Validate);
            }
            v.first(|s| s.read(&path, limit))
        })
    }

    /// Probe the visible file on the blocking pool.
    pub fn metadata(&self, e: &Executor, path: Path) -> AsyncHandle<Result<Stamp, Stage>> {
        let v = self.clone();
        e.unblock(move || v.first(|s| s.metadata(&path)))
    }

    /// The sorted union of the names every mount lists, at most [`MAX_LIST`].
    pub fn list(&self, e: &Executor, path: Path) -> AsyncHandle<Result<Vec<String>, Stage>> {
        let v = self.clone();
        e.unblock(move || {
            let mut set = BTreeSet::new();
            let mut found = false;
            for m in &v.mounts {
                match m.source.list(&path) {
                    Ok(names) => {
                        found = true;
                        set.extend(names);
                        if set.len() > MAX_LIST {
                            return Err(Stage::Validate);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(_) => return Err(Stage::Read),
                }
            }
            if !found {
                return Err(Stage::Read);
            }
            Ok(set.into_iter().collect())
        })
    }
}
