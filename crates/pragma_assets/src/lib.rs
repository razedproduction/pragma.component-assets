//! The pragma asset system: a virtual file system, requests with ids, polled completion,
//! hot reload and decoders of PNG, glTF and font files into neutral data.
//!
//! The host drives the server once per frame and applies each batch at the next frame
//! boundary, in request order, so loads can be recorded and replayed.
//!
//! ```
//! use pragma_assets::*;
//! use pragma_core::{jobs::{PoolConfig, ThreadPool}, tasks::{AsyncConfig, Executor}};
//!
//! let pool = ThreadPool::new(PoolConfig::default().with_workers(2))?;
//! let executor = Executor::new(&pool, AsyncConfig::default())?;
//! let font = (Path::new("/fonts/ui.ttf")?, b"OTTO\0\0\0\0\0\0\0\0".to_vec());
//! let mut vfs = Vfs::default();
//! // A project directory in an application: vfs.mount(0, DirectorySource::new(dir));
//! vfs.mount(0, MemorySource::from_iter([font]));
//! let mut server = AssetServer::new(executor, vfs, ServerConfig::default());
//! builtins(&mut server);
//!
//! let font = server.load::<FontBytes>("/fonts/ui.ttf")?;
//! assert!(server.load::<Image>("/fonts/ui.ttf").is_err()); // One type per path.
//!
//! // Frame N: collect.
//! let mut batch = vec![];
//! while batch.is_empty() {
//!     batch.extend(server.poll_completed());
//!     batch.extend(server.poll_reloads());
//!     std::thread::yield_now();
//! }
//! batch.sort_by_key(Completion::id);
//! // Frame N + 1: apply in order.
//! for event in &batch {
//!     if let Some(error) = event.error() {
//!         eprintln!("{error}");
//!     }
//!     server.apply(event);
//! }
//! assert_eq!(server.get(&font).map(|f| f.0.len()), Some(12));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]
pub use pragma_assets_core::*;
pub use pragma_assets_formats::*;
pub use pragma_assets_mesh as mesh;
pub use pragma_assets_server::*;
pub use pragma_assets_vfs::*;

/// Register [`Png`], [`Font`] and [`Gltf`].
pub fn builtins(server: &mut AssetServer) {
    server.register(Png);
    server.register(Font);
    server.register(Gltf)
}

/// Request every image of a published scene, in document order. Keep the handles: they keep
/// the images loaded and watched.
///
/// # Errors
///
/// The first request the server refuses.
pub fn textures(
    server: &mut AssetServer,
    scene: &GltfScene,
) -> Result<Vec<Handle<Image>>, AssetError> {
    scene.images.iter().map(|p| server.load(p.name())).collect()
}
