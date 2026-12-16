//! Editor integration.
use pragma_assets::*;
use pragma_core::{
    jobs::{PoolConfig, ThreadPool},
    tasks::{AsyncConfig, Executor},
};
use std::{
    fs,
    time::{Duration, Instant},
};
fn wait(mut poll: impl FnMut() -> Vec<Completion>) -> Vec<Completion> {
    let start = Instant::now();
    loop {
        let events = poll();
        if !events.is_empty() {
            return events;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::yield_now()
    }
}
#[test]
fn publication() {
    let pool = ThreadPool::new(PoolConfig::default().with_workers(1)).unwrap();
    let e = Executor::new(&pool, AsyncConfig::default()).unwrap();
    let root = std::env::temp_dir().join(format!("editor_{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let file = root.join("a.ttf");
    fs::write(&file, b"OTTO00000000").unwrap();
    let mut v = Vfs::default();
    v.mount(0, DirectorySource(root.clone()));
    let mut s = AssetServer::new(
        e,
        v,
        ServerConfig {
            interval: Duration::ZERO,
            ..Default::default()
        },
    );
    builtins(&mut s);
    let h = s.load::<FontBytes>("/a.ttf").unwrap();
    let second = s.load::<FontBytes>("/./a.ttf").unwrap();
    assert_eq!(h.count(), 2);
    let weak = h.downgrade();
    let batch = wait(|| s.poll_completed());
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[1].id(), second.id());
    assert!(s.get(&h).is_none());
    s.apply(&batch[0]);
    let old = s.get(&h).unwrap();
    for (data, failed) in [("bad", true), ("OTTO1111111111", false)] {
        fs::write(&file, data).unwrap();
        let events = wait(|| s.poll_reloads());
        assert_eq!(events[0].error().is_some(), failed);
        s.apply(&events[0]);
        assert_eq!(s.get(&h).unwrap().0 == old.0, failed)
    }
    drop((h, second));
    assert!(weak.upgrade().is_none());
    fs::remove_dir_all(root).unwrap()
}
#[test]
fn limits() {
    let c = ServerConfig {
        bytes: 1,
        ..Default::default()
    };
    let p = Path::new("/x").unwrap();
    assert!(Font.decode(b"OTTO00000000", &LoadCx(&p, &c, &[])).is_err());
}
#[test]
#[ignore = "Khronos Box, BoxTextured and image-png checkout under target/samples"]
fn samples() {
    let root = std::path::Path::new("../../target/samples");
    let c = ServerConfig::default();
    let p = Path::new("/x").unwrap();
    let cx = LoadCx(&p, &c, &[]);
    for name in ["Box.glb", "BoxTextured.gltf"] {
        let data = fs::read(root.join(name)).unwrap();
        let deps: Vec<_> = Gltf
            .dependencies(&data, &cx)
            .unwrap()
            .iter()
            .map(|x| fs::read(root.join(x.name().trim_start_matches('/'))).unwrap())
            .collect();
        let scene = Gltf.decode(&data, &LoadCx(&p, &c, &deps)).unwrap();
        assert_eq!(scene.meshes[0][0].indices.len(), 36);
        for path in scene.images {
            Png.decode(
                &fs::read(root.join(path.name().trim_start_matches('/'))).unwrap(),
                &cx,
            )
            .unwrap();
        }
    }
    let mut count = 0;
    for entry in fs::read_dir(root.join("suite/tests/pngsuite")).unwrap() {
        let f = entry.unwrap();
        if f.file_name().to_string_lossy().starts_with("basn")
            && f.path().extension().unwrap() == "png"
        {
            let b = fs::read(f.path()).unwrap();
            Png.decode(&b, &cx).unwrap();
            assert!(
                Png.decode(&b, &LoadCx(&p, &ServerConfig { edge: 1, ..c }, &[]))
                    .is_err()
            );
            count += 1
        }
    }
    assert!(count >= 15);
    println!("{count} PNGs")
}
#[test]
fn invalid_position_reference() {
    let p = Path::new("/x").unwrap();
    let bad=br#"{"asset":{"version":"2.0"},"meshes":[{"primitives":[{"attributes":{"POSITION":99}}]}]}"#;
    assert!(
        Gltf.decode(bad, &LoadCx(&p, &ServerConfig::default(), &[]))
            .is_err()
    );
}
#[test]
fn overlays() {
    let pool = ThreadPool::new(PoolConfig::default().with_workers(1)).unwrap();
    let e = Executor::new(&pool, AsyncConfig::default()).unwrap();
    let mut v = Vfs::default();
    for (priority, name, data) in [(0, "/z", 0), (2, "/z", 1), (2, "/z", 2), (0, "/a", 3)] {
        let mut m = MemorySource::default();
        m.0.insert(Path::new(name).unwrap(), vec![data]);
        v.mount(priority, m)
    }
    assert_eq!(
        v.read(&e, Path::new("/z").unwrap(), 1)
            .wait()
            .unwrap()
            .unwrap(),
        [1]
    );
    assert_eq!(
        v.list(&e, Path::new("/").unwrap()).wait().unwrap().unwrap(),
        ["a", "z"]
    );
    assert!(
        v.read(&e, Path::new("/z").unwrap(), 0)
            .wait()
            .unwrap()
            .is_err()
    );
}

#[test]
fn incomplete_dependency_and_cache_hit() {
    let pool = ThreadPool::new(PoolConfig::default().with_workers(1)).unwrap();
    let e = Executor::new(&pool, AsyncConfig::default()).unwrap();
    let mut mem = MemorySource::default();
    mem.0.insert(
        Path::new("/a.gltf").unwrap(),
        br#"{"asset":{"version":"2.0"},"buffers":[{"uri":"missing.bin","byteLength":4}]}"#.to_vec(),
    );
    let mut v = Vfs::default();
    v.mount(0, mem);
    let mut server = AssetServer::new(
        e,
        v,
        ServerConfig {
            capacity: 1,
            ..Default::default()
        },
    );
    builtins(&mut server);
    let h = server.load::<GltfScene>("/a.gltf").unwrap();
    assert!(server.load::<Image>("/a.gltf").is_err());
    assert!(server.load::<GltfScene>("/a.gltf").is_err());
    let batch = wait(|| server.poll_completed());
    let result = &batch[0];
    assert_eq!(result.id(), h.id());
    assert_eq!(result.hash(), None);
    assert_eq!(
        result.error(),
        Some(&AssetError("/missing.bin".into(), Stage::Read))
    );
    let cached = server.load::<GltfScene>("/a.gltf").unwrap();
    assert_eq!(cached.id(), 2);
    assert_eq!(server.poll_completed()[0].id(), cached.id());
}

#[test]
fn hostile_names() {
    for name in [
        "C:/x",
        "//host/share",
        "/../x",
        "/a/../../x",
        "/a\\b",
        "/x:stream",
        "/CON.txt",
        "/a/%2e%2e",
    ] {
        assert!(Path::new(name).is_err(), "{name}");
    }
    let p = Path::new("/a//./model.gltf").unwrap();
    assert_eq!(p.sibling("a.png").unwrap().name(), "/a/a.png");
    assert!(p.sibling("/root.png").is_err());
}
