//! Frame-driven asset publication.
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
/// Caller sequence number.
pub type RequestId = u64;
/// Strong slot reference.
#[derive(Debug)]
pub struct Handle<T> {
    id: u64,
    path: Path,
    key: Arc<()>,
    marker: PhantomData<T>,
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
    /// Stable across clones.
    pub fn id(&self) -> RequestId {
        self.id
    }
    /// User-owned references.
    pub fn count(&self) -> usize {
        Arc::strong_count(&self.key)
    }
    /// Non-owning reference.
    pub fn downgrade(&self) -> WeakHandle<T> {
        WeakHandle(
            self.id,
            self.path.clone(),
            Arc::downgrade(&self.key),
            PhantomData,
        )
    }
}
/// Non-owning slot reference.
#[derive(Debug)]
pub struct WeakHandle<T>(u64, Path, Weak<()>, PhantomData<T>);
impl<T> WeakHandle<T> {
    /// Retain while a strong owner exists.
    pub fn upgrade(&self) -> Option<Handle<T>> {
        Some(Handle {
            id: self.0,
            path: self.1.clone(),
            key: self.2.upgrade()?,
            marker: PhantomData,
        })
    }
}
type Hash = [u8; 32];
#[derive(Clone, Debug)]
struct Candidate {
    stamp: Option<Stamp>,
    hash: Option<Hash>,
    data: Result<Value, AssetError>,
}
/// Apply only at the subsequent frame boundary.
#[derive(Clone, Debug)]
pub struct Completion {
    id: u64,
    path: Path,
    generation: u64,
    c: Candidate,
    owner: Arc<()>,
}
impl Completion {
    /// Request or original watched ID.
    pub fn id(&self) -> RequestId {
        self.id
    }
    /// Source identity.
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// Complete input digest.
    pub fn hash(&self) -> Option<Hash> {
        self.c.hash
    }
    /// Failure details.
    pub fn error(&self) -> Option<&AssetError> {
        self.c.data.as_ref().err()
    }
    /// Monotonic candidate version.
    pub fn generation(&self) -> u64 {
        self.generation
    }
}
trait Dyn: Send + Sync {
    fn ty(&self) -> TypeId;
    fn matches(&self, e: &str, b: &[u8]) -> bool;
    fn deps(&self, b: &[u8], c: &LoadCx<'_>) -> Result<Vec<Path>, Stage>;
    fn run(&self, b: &[u8], c: &LoadCx<'_>) -> Result<Value, Stage>;
}
impl<L: Loader> Dyn for L {
    fn ty(&self) -> TypeId {
        TypeId::of::<L::Output>()
    }
    fn matches(&self, e: &str, b: &[u8]) -> bool {
        self.accepts(e, b)
    }
    fn deps(&self, b: &[u8], c: &LoadCx<'_>) -> Result<Vec<Path>, Stage> {
        self.dependencies(b, c)
    }
    fn run(&self, b: &[u8], c: &LoadCx<'_>) -> Result<Value, Stage> {
        Ok(Arc::new(self.decode(b, c)?))
    }
}
struct Slot {
    ty: TypeId,
    key: Weak<()>,
    first: u64,
    waiting: Vec<u64>,
    job: Option<AsyncHandle<Option<Candidate>>>,
    latest: Option<Candidate>,
    visible: Option<Value>,
    generation: u64,
    applied: u64,
    last: Instant,
}
/// Single caller. Inject the application's shared executor.
pub struct AssetServer {
    owner: Arc<()>,
    e: Executor,
    v: Vfs,
    c: ServerConfig,
    registry: Vec<Arc<dyn Dyn>>,
    slots: BTreeMap<Path, Slot>,
    next: u64,
    pending: usize,
}
impl std::fmt::Debug for AssetServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("AssetServer").field(&self.next).finish()
    }
}
impl AssetServer {
    /// Empty registry.
    pub fn new(e: Executor, v: Vfs, c: ServerConfig) -> Self {
        Self {
            owner: Arc::new(()),
            e,
            v,
            c,
            registry: vec![],
            slots: BTreeMap::new(),
            next: 0,
            pending: 0,
        }
    }
    /// Add a loader before requesting its type.
    pub fn register(&mut self, l: impl Loader) {
        self.registry.push(Arc::new(l))
    }
    /// Enqueue without waiting.
    pub fn load<T: 'static>(&mut self, name: &str) -> Result<Handle<T>, AssetError> {
        let err = |s| AssetError(name.chars().take(4096).collect(), s);
        let p = Path::new(name).map_err(err)?;
        let ty = TypeId::of::<T>();
        if !self.registry.iter().any(|l| l.ty() == ty)
            || self.slots.get(&p).is_some_and(|s| s.ty != ty)
        {
            return Err(err(Stage::Validate));
        }
        if self.pending >= self.c.capacity
            || self.slots.len() >= self.c.capacity && !self.slots.contains_key(&p)
        {
            return Err(err(Stage::Busy));
        }
        let id = self.next.checked_add(1).ok_or_else(|| err(Stage::Busy))?;
        self.next = id;
        self.pending = self.pending.saturating_add(1);
        if !self.slots.contains_key(&p) {
            let job = self.start(p.clone(), ty, None);
            self.slots.insert(
                p.clone(),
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
        let s = self.slots.get_mut(&p).ok_or_else(|| err(Stage::Busy))?;
        s.waiting.push(id);
        let key = s.key.upgrade().unwrap_or_default();
        s.key = Arc::downgrade(&key);
        Ok(Handle {
            id,
            path: p,
            key,
            marker: PhantomData,
        })
    }
    fn start(
        &self,
        p: Path,
        ty: TypeId,
        previous: Option<Option<Stamp>>,
    ) -> AsyncHandle<Option<Candidate>> {
        let (v, e, c, r) = (
            self.v.clone(),
            self.e.clone(),
            self.c,
            self.registry.clone(),
        );
        self.e.spawn_async(async move {
            let stamp = v.metadata(&e, p.clone()).await;
            let current = stamp.as_ref().ok().and_then(|x| x.as_ref().ok()).copied();
            if stamp.is_ok() && Some(current) == previous {
                return None;
            }
            let mut hash = None;
            let mut source = p.clone();
            let data = async {
                stamp.map_err(|_| Stage::Busy)??;
                let b = v
                    .read(&e, p.clone(), c.file.min(c.bytes))
                    .await
                    .map_err(|_| Stage::Busy)??;
                let mut h = blake3::Hasher::new();
                h.update(&(b.len() as u64).to_le_bytes()).update(&b);
                hash = Some(*h.finalize().as_bytes());
                let ext = p
                    .name()
                    .rsplit('.')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let mut loaders = r
                    .iter()
                    .filter(|l| l.ty() == ty && l.matches(&ext, b.get(..32).unwrap_or(&b)));
                let l = loaders.next().ok_or(Stage::Decode)?;
                if loaders.next().is_some() {
                    return Err(Stage::Validate);
                }
                let names = l.deps(&b, &LoadCx(&p, &c, &[]))?;
                if names.len() > c.references {
                    return Err(Stage::Validate);
                }
                let mut inputs = vec![];
                let mut budget = c;
                budget.bytes = c.bytes.saturating_sub(b.len());
                for path in names {
                    source = path.clone();
                    hash = None;
                    if path == p || c.depth == 0 {
                        return Err(Stage::Validate);
                    }
                    let bytes = v
                        .read(&e, path, c.file.min(budget.bytes))
                        .await
                        .map_err(|_| Stage::Busy)??;
                    budget.bytes = budget.bytes.saturating_sub(bytes.len());
                    h.update(&(bytes.len() as u64).to_le_bytes()).update(&bytes);
                    inputs.push(bytes)
                }
                hash = Some(*h.finalize().as_bytes());
                source = p.clone();
                l.run(&b, &LoadCx(&p, &budget, &inputs))
            }
            .await
            .map_err(|s| AssetError(source.name().into(), s));
            Some(Candidate {
                stamp: current,
                hash,
                data,
            })
        })
    }
    /// Drain ready caller requests.
    pub fn poll_completed(&mut self) -> Vec<Completion> {
        self.poll(false)
    }
    /// Drive periodic probes and drain replacements.
    pub fn poll_reloads(&mut self) -> Vec<Completion> {
        self.poll(true)
    }
    fn poll(&mut self, reload: bool) -> Vec<Completion> {
        let mut out = vec![];
        let mut probes = vec![];
        for (p, s) in &mut self.slots {
            if reload == s.latest.is_some() {
                if let Some(result) = s.job.as_mut().and_then(AsyncHandle::poll_ready) {
                    s.job = None;
                    s.last = Instant::now();
                    if let Some(c) = result.unwrap_or_else(|_| {
                        Some(Candidate {
                            stamp: None,
                            hash: None,
                            data: Err(AssetError(p.name().into(), Stage::Busy)),
                        })
                    }) {
                        s.generation = s.generation.saturating_add(1);
                        if reload {
                            out.push(Completion {
                                id: s.first,
                                path: p.clone(),
                                generation: s.generation,
                                c: c.clone(),
                                owner: self.owner.clone(),
                            })
                        }
                        s.latest = Some(c);
                    }
                }
                if reload
                    && s.job.is_none()
                    && s.last.elapsed() >= self.c.interval
                    && probes.len() < 16
                {
                    probes.push(p.clone())
                }
            }
            if !reload && let Some(c) = &s.latest {
                for id in s.waiting.drain(..) {
                    self.pending = self.pending.saturating_sub(1);
                    out.push(Completion {
                        id,
                        path: p.clone(),
                        generation: s.generation,
                        c: c.clone(),
                        owner: self.owner.clone(),
                    })
                }
            }
        }
        for p in probes {
            if let Some(s) = self.slots.get(&p) {
                let job = self.start(p.clone(), s.ty, s.latest.as_ref().map(|x| x.stamp));
                if let Some(s) = self.slots.get_mut(&p) {
                    s.job = Some(job)
                }
            }
        }
        out.sort_by_key(Completion::id);
        out
    }
    /// Publish successful versions once, ignoring stale or foreign records.
    pub fn apply(&mut self, event: &Completion) {
        if Arc::ptr_eq(&self.owner, &event.owner)
            && let Some(s) = self.slots.get_mut(&event.path)
            && event.generation > s.applied
        {
            s.applied = event.generation;
            if let Ok(data) = &event.c.data {
                s.visible = Some(data.clone())
            }
        }
    }
    /// Current published version.
    pub fn get<T: Send + Sync + 'static>(&self, h: &Handle<T>) -> Option<Arc<T>> {
        let s = self.slots.get(&h.path)?;
        if !s.key.ptr_eq(&Arc::downgrade(&h.key)) {
            return None;
        }
        s.visible.clone()?.downcast().ok()
    }
}
