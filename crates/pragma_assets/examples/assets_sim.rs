//! Replay a recorded batch at frame 2.
use pragma_assets::*;
use pragma_core::{
    jobs::{PoolConfig, ThreadPool},
    tasks::{AsyncConfig, Executor},
};
use std::time::{Duration, Instant};
fn run(workers: usize, source: impl Source + 'static) -> Result<Vec<Option<[u8; 32]>>, String> {
    let pool = ThreadPool::new(PoolConfig::default().with_workers(workers))
        .map_err(|e| format!("{e:?}"))?;
    let e = Executor::new(&pool, AsyncConfig::default()).map_err(|e| format!("{e:?}"))?;
    let mut v = Vfs::default();
    v.mount(0, source);
    let mut server = AssetServer::new(e, v, ServerConfig::default());
    builtins(&mut server);
    let mut handles = vec![];
    for path in ["/a.ttf", "/b.ttf", "/a.ttf"] {
        handles.push(
            server
                .load::<FontBytes>(path)
                .map_err(|e| format!("{e:?}"))?,
        )
    }
    let start = Instant::now();
    let mut batch = vec![];
    while batch.len() < handles.len() {
        batch.extend(server.poll_completed());
        if start.elapsed() > Duration::from_secs(5) {
            return Err("timeout".into());
        }
        std::thread::yield_now()
    }
    batch.sort_by_key(Completion::id);
    for event in &batch {
        if let Some(e) = event.error() {
            return Err(format!("{e:?}"));
        }
        server.apply(event)
    }
    let mut digest = blake3::Hasher::new();
    for event in &batch {
        digest.update(&event.id().to_le_bytes());
        digest.update(&event.hash().ok_or("missing hash")?);
    }
    let hashes = vec![Some(*digest.finalize().as_bytes())];
    println!("workers={workers} frame=2 {hashes:?}");
    Ok(hashes)
}
fn main() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("assets_sim_{}", std::process::id()));
    std::fs::create_dir(&root).map_err(|e| e.to_string())?;
    let mut mem = MemorySource::default();
    for name in ["a.ttf", "b.ttf"] {
        let b = format!("OTTO00000000{name}").into_bytes();
        std::fs::write(root.join(name), &b).map_err(|e| e.to_string())?;
        mem.0.insert(
            Path::new(&format!("/{name}")).map_err(|e| format!("{e:?}"))?,
            b,
        );
    }
    let expected = run(1, MemorySource(mem.0.clone()))?;
    for actual in [
        run(4, mem)?,
        run(1, DirectorySource(root.clone()))?,
        run(4, DirectorySource(root.clone()))?,
    ] {
        if actual != expected {
            return Err("replay mismatch".into());
        }
    }
    std::fs::remove_dir_all(root).map_err(|e| e.to_string())
}
