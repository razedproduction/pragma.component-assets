//! Frame-driven asset requests, publication and hot reload (DECISIONS #2, #3, #6).
//!
//! The server is driven from one thread. `load` returns a handle at once; reads and decoding
//! run on the executor. Once per frame the host drains [`AssetServer::poll_completed`] and
//! [`AssetServer::poll_reloads`], records the batch, and on the next frame boundary calls
//! [`AssetServer::apply`] on each record in [`RequestId`] order. Only then does
//! [`AssetServer::get`] see the new version.
//!
//! ```
//! use pragma_assets_core::{LoadCx, Loader, Path, ServerConfig, Stage};
//! use pragma_assets_server::AssetServer;
//! use pragma_assets_vfs::{MemorySource, Vfs};
//! use pragma_core::{jobs::{PoolConfig, ThreadPool}, tasks::{AsyncConfig, Executor}};
//!
//! struct Text;
//! impl Loader for Text {
//!     type Output = String;
//!     fn extensions(&self) -> &[&str] {
//!         &["txt"]
//!     }
//!     fn decode(&self, bytes: &[u8], _: &LoadCx<'_>) -> Result<String, Stage> {
//!         String::from_utf8(bytes.to_vec()).map_err(|_| Stage::Decode)
//!     }
//! }
//!
//! let pool = ThreadPool::new(PoolConfig::default().with_workers(2))?;
//! let executor = Executor::new(&pool, AsyncConfig::default())?;
//! let mut vfs = Vfs::default();
//! vfs.mount(0, MemorySource::from_iter([(Path::new("/hello.txt")?, b"hello".to_vec())]));
//! let mut server = AssetServer::new(executor, vfs, ServerConfig::default());
//! server.register(Text);
//!
//! let handle = server.load::<String>("/hello.txt")?;
//! let batch = loop {
//!     let batch = server.poll_completed();
//!     if !batch.is_empty() {
//!         break batch;
//!     }
//!     std::thread::yield_now();
//! };
//! assert_eq!(batch[0].id(), handle.id());
//! assert!(server.get(&handle).is_none()); // Not visible until applied.
//! for event in &batch {
//!     server.apply(event);
//! }
//! assert_eq!(server.get(&handle).as_deref().map(String::as_str), Some("hello"));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]
use pragma_assets_core::*;
use pragma_assets_vfs::{Stamp, Vfs};
use pragma_core::tasks::{AsyncHandle, Executor};
use std::{
    any::TypeId,
    collections::BTreeMap,
    marker::PhantomData,
    sync::{Arc, Weak},
    time::Instant,
};

/// Caller-ordered request number, starting at 1. Duplicate requests get their own.
pub type RequestId = u64;

/// A strong reference to an asset slot, keeping it loaded and watched.
#[derive(Debug)]
pub struct Handle<T> {
    id: RequestId,
    path: Path,
    key: Arc<()>,
    marker: PhantomData<fn() -> T>,
}

impl<T> Clone for Handle<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            path: self.path.clone(),
            key: self.key.clone(),
            marker: PhantomData,
        }
    }
}

impl<T> Handle<T> {
    /// The request that created it; clones keep it.
    pub fn id(&self) -> RequestId {
        self.id
    }

    /// The normalized path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Strong handles to the same slot, this one included.
    pub fn count(&self) -> usize {
        Arc::strong_count(&self.key)
    }

    /// A reference that does not keep the slot.
    pub fn downgrade(&self) -> WeakHandle<T> {
        WeakHandle {
            id: self.id,
            path: self.path.clone(),
            key: Arc::downgrade(&self.key),
            marker: PhantomData,
        }
    }
}

/// A non-owning reference to an asset slot.
#[derive(Debug)]
pub struct WeakHandle<T> {
    id: RequestId,
    path: Path,
    key: Weak<()>,
    marker: PhantomData<fn() -> T>,
}

impl<T> Clone for WeakHandle<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            path: self.path.clone(),
            key: self.key.clone(),
            marker: PhantomData,
        }
    }
}

impl<T> WeakHandle<T> {
    /// A strong handle while another one exists.
    pub fn upgrade(&self) -> Option<Handle<T>> {
        Some(Handle {
            id: self.id,
            path: self.path.clone(),
            key: self.key.upgrade()?,
            marker: PhantomData,
        })
    }
}

#[derive(Clone, Debug)]
struct Candidate {
    stamp: Option<Stamp>,
    hash: Option<ContentHash>,
    data: Result<Value, AssetError>,
}

/// A finished request or reload: data for the host to record and apply at the next frame
/// boundary.
#[derive(Clone, Debug)]
pub struct Completion {
    id: RequestId,
    path: Path,
    generation: u64,
    candidate: Candidate,
    owner: Arc<()>,
}

impl Completion {
    /// The request, or for a reload the first request of the slot.
    pub fn id(&self) -> RequestId {
        self.id
    }

    /// The asset.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// BLAKE3 of the source and its dependencies, each preceded by its length as a
    /// little-endian `u64`; `None` when a required input could not be read completely.
    pub fn hash(&self) -> Option<ContentHash> {
        self.candidate.hash
    }

    /// The failure, if the candidate failed.
    pub fn error(&self) -> Option<&AssetError> {
        self.candidate.data.as_ref().err()
    }

    /// The slot's candidate version, increasing by one per finished load or reload.
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

trait Dyn: Send + Sync {
    fn ty(&self) -> TypeId;
    fn extension(&self, ext: &str) -> bool;
    fn sniffs(&self, header: &[u8]) -> bool;
    fn deps(&self, bytes: &[u8], cx: &LoadCx<'_>) -> Result<Vec<Path>, Stage>;
    fn run(&self, bytes: &[u8], cx: &LoadCx<'_>) -> Result<Value, Stage>;
}

impl<L: Loader> Dyn for L {
    fn ty(&self) -> TypeId {
        TypeId::of::<L::Output>()
    }
    fn extension(&self, ext: &str) -> bool {
        self.extensions()
            .iter()
            .any(|e| e.eq_ignore_ascii_case(ext))
    }
    fn sniffs(&self, header: &[u8]) -> bool {
        self.sniff(header)
    }
    fn deps(&self, bytes: &[u8], cx: &LoadCx<'_>) -> Result<Vec<Path>, Stage> {
        self.dependencies(bytes, cx)
    }
    fn run(&self, bytes: &[u8], cx: &LoadCx<'_>) -> Result<Value, Stage> {
        Ok(Arc::new(self.decode(bytes, cx)?))
    }
}

type Loaders = Vec<Arc<dyn Dyn>>;

fn one<'a>(
    mut it: impl Iterator<Item = &'a Arc<dyn Dyn>>,
) -> Option<Result<&'a Arc<dyn Dyn>, Stage>> {
    let first = it.next()?;
    Some(match it.next() {
        Some(_) => Err(Stage::Validate),
        None => Ok(first),
    })
}

/// Sniffed magic bytes first, then the extension; exactly one loader must match.
fn select<'a>(
    loaders: &'a Loaders,
    ty: TypeId,
    ext: Option<&str>,
    header: &[u8],
) -> Result<&'a Arc<dyn Dyn>, Stage> {
    let typed = || loaders.iter().filter(move |l| l.ty() == ty);
    one(typed().filter(|l| l.sniffs(header)))
        .or_else(|| one(typed().filter(|l| ext.is_some_and(|e| l.extension(e)))))
        .unwrap_or(Err(Stage::Decode))
}

struct Slot {
    ty: TypeId,
    key: Weak<()>,
    first: RequestId,
    waiting: Vec<RequestId>,
    job: Option<AsyncHandle<Option<Candidate>>>,
    latest: Option<Candidate>,
    visible: Option<Value>,
    generation: u64,
    applied: u64,
    last: Instant,
}

/// Requests, publication and reloads for one caller thread. Inject the application's
/// executor; the server starts no threads.
pub struct AssetServer {
    owner: Arc<()>,
    executor: Executor,
    vfs: Vfs,
    config: ServerConfig,
    loaders: Loaders,
    slots: BTreeMap<Path, Slot>,
    next: RequestId,
    pending: usize,
}

impl std::fmt::Debug for AssetServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssetServer")
            .field("vfs", &self.vfs)
            .field("loaders", &self.loaders.len())
            .field("slots", &self.slots.len())
            .field("next", &self.next)
            .field("pending", &self.pending)
            .finish()
    }
}

impl AssetServer {
    /// A server with no loaders.
    pub fn new(executor: Executor, vfs: Vfs, config: ServerConfig) -> Self {
        Self {
            owner: Arc::new(()),
            executor,
            vfs,
            config,
            loaders: vec![],
            slots: BTreeMap::new(),
            next: 0,
            pending: 0,
        }
    }

    /// The limits in effect.
    pub fn config(&self) -> &ServerConfig {
        &self.config
    }

    /// Add a loader. Loaders registered for the same type and extension are told apart by
    /// their magic bytes; when neither decides, the load fails with [`Stage::Validate`].
    pub fn register(&mut self, loader: impl Loader) {
        self.loaders.push(Arc::new(loader))
    }

    /// Request `T` from `name` without waiting. A path already loaded or loading is shared,
    /// but the request still gets its own id and completion.
    ///
    /// # Errors
    ///
    /// [`Stage::Validate`] for an invalid path, a type with no loader or a path loaded as
    /// another type; [`Stage::Busy`] at capacity.
    pub fn load<T: 'static>(&mut self, name: &str) -> Result<Handle<T>, AssetError> {
        let err = |stage| AssetError::new(name, stage);
        let path = Path::new(name).map_err(err)?;
        let ty = TypeId::of::<T>();
        if !self.loaders.iter().any(|l| l.ty() == ty)
            || self.slots.get(&path).is_some_and(|s| s.ty != ty)
        {
            return Err(err(Stage::Validate));
        }
        if self.pending >= self.config.capacity
            || self.slots.len() >= self.config.capacity && !self.slots.contains_key(&path)
        {
            return Err(err(Stage::Busy));
        }
        let id = self.next.checked_add(1).ok_or_else(|| err(Stage::Busy))?;
        if !self.slots.contains_key(&path) {
            let job = self.start(path.clone(), ty, None);
            self.slots.insert(
                path.clone(),
                Slot {
                    ty,
                    key: Weak::new(),
                    first: id,
                    waiting: vec![],
                    job: Some(job),
                    latest: None,
                    visible: None,
                    generation: 0,
                    applied: 0,
                    last: Instant::now(),
                },
            );
        }
        let slot = self.slots.get_mut(&path).ok_or_else(|| err(Stage::Busy))?;
        self.next = id;
        self.pending = self.pending.saturating_add(1);
        slot.waiting.push(id);
        let key = slot.key.upgrade().unwrap_or_default();
        slot.key = Arc::downgrade(&key);
        Ok(Handle {
            id,
            path,
            key,
            marker: PhantomData,
        })
    }

    fn start(
        &self,
        path: Path,
        ty: TypeId,
        previous: Option<Option<Stamp>>,
    ) -> AsyncHandle<Option<Candidate>> {
        let (vfs, executor, config, loaders) = (
            self.vfs.clone(),
            self.executor.clone(),
            self.config,
            self.loaders.clone(),
        );
        self.executor.spawn_async(async move {
            let stamp = vfs.metadata(&executor, path.clone()).await;
            let current = stamp.as_ref().ok().and_then(|x| x.as_ref().ok()).copied();
            if stamp.is_ok() && Some(current) == previous {
                return None;
            }
            let mut hash = None;
            let mut failed = None;
            let data = async {
                stamp.map_err(|_| Stage::Busy)??;
                let limit = config.max_file_bytes.min(config.max_decoded_bytes);
                let bytes = vfs
                    .read(&executor, path.clone(), limit)
                    .await
                    .map_err(|_| Stage::Busy)??;
                let mut hasher = blake3::Hasher::new();
                hasher
                    .update(&(bytes.len() as u64).to_le_bytes())
                    .update(&bytes);
                hash = Some(*hasher.finalize().as_bytes());
                let header = bytes.get(..HEADER_LEN).unwrap_or(&bytes);
                let loader = select(&loaders, ty, path.extension(), header)?;
                let names = loader.deps(&bytes, &LoadCx::new(&path, &config, &[]))?;
                if names.len() > config.max_references {
                    return Err(Stage::Validate);
                }
                let mut inputs = Vec::with_capacity(names.len());
                let mut budget = config;
                budget.max_decoded_bytes = config.max_decoded_bytes.saturating_sub(bytes.len());
                for name in names {
                    hash = None;
                    failed = Some(name.clone());
                    if name == path {
                        return Err(Stage::Validate);
                    }
                    let limit = config.max_file_bytes.min(budget.max_decoded_bytes);
                    let input = vfs
                        .read(&executor, name, limit)
                        .await
                        .map_err(|_| Stage::Busy)??;
                    budget.max_decoded_bytes = budget.max_decoded_bytes.saturating_sub(input.len());
                    hasher
                        .update(&(input.len() as u64).to_le_bytes())
                        .update(&input);
                    inputs.push(input)
                }
                hash = Some(*hasher.finalize().as_bytes());
                failed = None;
                loader.run(&bytes, &LoadCx::new(&path, &budget, &inputs))
            }
            .await
            .map_err(|stage| {
                let error = AssetError::new(path.name(), stage);
                match failed {
                    Some(input) => error.with_input(input),
                    None => error,
                }
            });
            Some(Candidate {
                stamp: current,
                hash,
                data,
            })
        })
    }

    /// Drain finished requests, ordered by id, without blocking. Each accepted request
    /// completes exactly once.
    pub fn poll_completed(&mut self) -> Vec<Completion> {
        self.poll(false)
    }

    /// Start due probes of loaded files and drain finished reloads, without blocking. A
    /// reload completes only when the file's size or modification time changed.
    pub fn poll_reloads(&mut self) -> Vec<Completion> {
        self.poll(true)
    }

    fn poll(&mut self, reload: bool) -> Vec<Completion> {
        let mut out = vec![];
        let mut probes = vec![];
        for (path, slot) in &mut self.slots {
            if reload == slot.latest.is_some() {
                if let Some(result) = slot.job.as_mut().and_then(AsyncHandle::poll_ready) {
                    slot.job = None;
                    slot.last = Instant::now();
                    let candidate = result.unwrap_or_else(|_| {
                        Some(Candidate {
                            stamp: None,
                            hash: None,
                            data: Err(AssetError::new(path.name(), Stage::Busy)),
                        })
                    });
                    if let Some(candidate) = candidate {
                        slot.generation = slot.generation.saturating_add(1);
                        if reload {
                            out.push(Completion {
                                id: slot.first,
                                path: path.clone(),
                                generation: slot.generation,
                                candidate: candidate.clone(),
                                owner: self.owner.clone(),
                            })
                        }
                        slot.latest = Some(candidate);
                    }
                }
                if reload
                    && slot.job.is_none()
                    && slot.last.elapsed() >= self.config.watch_interval
                    && probes.len() < self.config.max_probes_per_poll
                {
                    probes.push(path.clone())
                }
            }
            if !reload && let Some(candidate) = &slot.latest {
                for id in slot.waiting.drain(..) {
                    self.pending = self.pending.saturating_sub(1);
                    out.push(Completion {
                        id,
                        path: path.clone(),
                        generation: slot.generation,
                        candidate: candidate.clone(),
                        owner: self.owner.clone(),
                    })
                }
            }
        }
        for path in probes {
            if let Some(slot) = self.slots.get(&path) {
                let previous = slot.latest.as_ref().map(|c| c.stamp);
                let job = self.start(path.clone(), slot.ty, previous);
                if let Some(slot) = self.slots.get_mut(&path) {
                    slot.job = Some(job)
                }
            }
        }
        out.sort_by_key(Completion::id);
        out
    }

    /// Publish a recorded completion. Successful candidates newer than the published one
    /// become visible; failures and stale or foreign records leave the previous version.
    pub fn apply(&mut self, event: &Completion) {
        if Arc::ptr_eq(&self.owner, &event.owner)
            && let Some(slot) = self.slots.get_mut(&event.path)
            && event.generation > slot.applied
        {
            slot.applied = event.generation;
            if let Ok(data) = &event.candidate.data {
                slot.visible = Some(data.clone())
            }
        }
    }

    /// The published version, if any.
    pub fn get<T: Send + Sync + 'static>(&self, handle: &Handle<T>) -> Option<Arc<T>> {
        let slot = self.slots.get(&handle.path)?;
        if !slot.key.ptr_eq(&Arc::downgrade(&handle.key)) {
            return None;
        }
        slot.visible.clone()?.downcast().ok()
    }
}
