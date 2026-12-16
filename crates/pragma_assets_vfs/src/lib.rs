//! Priority overlay with blocking-pool access.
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
/// Length and modification time.
pub type Stamp = (u64, Option<SystemTime>);
/// Blocking source operations. Absence alone permits fallback.
pub trait Source: Send + Sync {
    /// Probe a file.
    fn metadata(&self, p: &Path) -> io::Result<Stamp>;
    /// Read at most limit bytes.
    fn read(&self, p: &Path, limit: usize) -> io::Result<Vec<u8>>;
    /// Direct children.
    fn list(&self, p: &Path) -> io::Result<Vec<String>>;
}
/// Immutable project.
#[derive(Debug, Default)]
pub struct MemorySource(pub BTreeMap<Path, Vec<u8>>);
impl Source for MemorySource {
    fn metadata(&self, p: &Path) -> io::Result<Stamp> {
        Ok((
            self.0.get(p).ok_or(io::ErrorKind::NotFound)?.len() as u64,
            None,
        ))
    }
    fn read(&self, p: &Path, n: usize) -> io::Result<Vec<u8>> {
        let b = self.0.get(p).ok_or(io::ErrorKind::NotFound)?;
        if b.len() > n {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(b.clone())
    }
    fn list(&self, p: &Path) -> io::Result<Vec<String>> {
        let prefix = format!("{}/", p.name().trim_end_matches('/'));
        let v: Vec<_> = self
            .0
            .keys()
            .filter_map(|k| {
                Some(
                    k.name()
                        .strip_prefix(&prefix)?
                        .split('/')
                        .next()?
                        .to_owned(),
                )
            })
            .collect();
        if v.is_empty() {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(v)
    }
}
/// Project directory. The host must prevent concurrent directory replacement.
#[derive(Debug)]
pub struct DirectorySource(pub PathBuf);
impl DirectorySource {
    fn resolve(&self, p: &Path) -> io::Result<PathBuf> {
        let root = self.0.canonicalize()?;
        let path = root.join(p.name().trim_start_matches('/')).canonicalize()?;
        if !path.starts_with(root) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(path)
    }
}
impl Source for DirectorySource {
    fn metadata(&self, p: &Path) -> io::Result<Stamp> {
        let m = fs::metadata(self.resolve(p)?)?;
        if !m.is_file() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok((m.len(), m.modified().ok()))
    }
    fn read(&self, p: &Path, n: usize) -> io::Result<Vec<u8>> {
        let mut b = vec![];
        fs::File::open(self.resolve(p)?)?
            .take((n as u64).saturating_add(1))
            .read_to_end(&mut b)?;
        if b.len() > n {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(b)
    }
    fn list(&self, p: &Path) -> io::Result<Vec<String>> {
        fs::read_dir(self.resolve(p)?)?
            .take(65537)
            .map(|e| {
                e?.file_name()
                    .into_string()
                    .map_err(|_| io::ErrorKind::InvalidData.into())
            })
            .collect()
    }
}
/// Root mounts in descending priority.
#[derive(Default, Clone)]
pub struct Vfs(Vec<(i32, Arc<dyn Source>)>);
impl std::fmt::Debug for Vfs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Vfs").field(&self.0.len()).finish()
    }
}
impl Vfs {
    /// Earlier registrations win ties.
    pub fn mount(&mut self, priority: i32, s: impl Source + 'static) {
        self.0.push((priority, Arc::new(s)));
        self.0.sort_by_key(|x| std::cmp::Reverse(x.0))
    }
    fn first<T>(&self, f: impl Fn(&dyn Source) -> io::Result<T>) -> Result<T, Stage> {
        for (_, s) in &self.0 {
            match f(s.as_ref()) {
                Ok(t) => return Ok(t),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(_) => return Err(Stage::Read),
            }
        }
        Err(Stage::Read)
    }
    /// Read with a preflight size check.
    pub fn read(&self, e: &Executor, p: Path, n: usize) -> AsyncHandle<Result<Vec<u8>, Stage>> {
        let v = self.clone();
        e.unblock(move || {
            if v.first(|s| s.metadata(&p))?.0 > n as u64 {
                return Err(Stage::Validate);
            }
            v.first(|s| s.read(&p, n))
        })
    }
    /// Probe the visible file.
    pub fn metadata(&self, e: &Executor, p: Path) -> AsyncHandle<Result<Stamp, Stage>> {
        let v = self.clone();
        e.unblock(move || v.first(|s| s.metadata(&p)))
    }
    /// Merge visible names.
    pub fn list(&self, e: &Executor, p: Path) -> AsyncHandle<Result<Vec<String>, Stage>> {
        let v = self.clone();
        e.unblock(move || {
            let mut set = BTreeSet::new();
            let mut found = false;
            for (_, s) in v.0 {
                match s.list(&p) {
                    Ok(names) => {
                        found = true;
                        set.extend(names);
                        if set.len() > 65536 {
                            return Err(Stage::Validate);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    _ => return Err(Stage::Read),
                }
            }
            if !found {
                return Err(Stage::Read);
            }
            Ok(set.into_iter().collect())
        })
    }
}
