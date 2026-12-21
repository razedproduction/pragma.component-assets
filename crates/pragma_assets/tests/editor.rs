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
    v.mount(0, DirectorySource::new(root.clone()));
    let mut s = AssetServer::new(
        e,
        v,
        ServerConfig {
            watch_interval: Duration::ZERO,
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
        // Replace the file in one step, as editors do. `fs::write` truncates first, and the
        // zero-interval watcher can observe the empty file and report an extra reload.
        let staged = root.join("a.ttf.tmp");
        fs::write(&staged, data).unwrap();
        fs::rename(&staged, &file).unwrap();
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
        max_decoded_bytes: 1,
        ..Default::default()
    };
    let p = Path::new("/x").unwrap();
    assert!(
        Font.decode(b"OTTO00000000", &LoadCx::new(&p, &c, &[]))
            .is_err()
    );
}
#[test]
#[ignore = "Khronos Box, BoxTextured and image-png checkout under target/samples"]
fn samples() {
    let root = std::path::Path::new("../../target/samples");
    let c = ServerConfig::default();
    let p = Path::new("/x").unwrap();
    let cx = LoadCx::new(&p, &c, &[]);
    for name in ["Box.glb", "BoxTextured.gltf"] {
        let data = fs::read(root.join(name)).unwrap();
        let deps: Vec<_> = Gltf
            .dependencies(&data, &cx)
            .unwrap()
            .iter()
            .map(|x| fs::read(root.join(x.name().trim_start_matches('/'))).unwrap())
            .collect();
        let scene = Gltf.decode(&data, &LoadCx::new(&p, &c, &deps)).unwrap();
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
                Png.decode(
                    &b,
                    &LoadCx::new(
                        &p,
                        &ServerConfig {
                            max_image_edge: 1,
                            ..c
                        },
                        &[]
                    )
                )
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
        Gltf.decode(bad, &LoadCx::new(&p, &ServerConfig::default(), &[]))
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
        m.insert(Path::new(name).unwrap(), vec![data]);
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
    mem.insert(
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
        Some(
            &AssetError::new("/a.gltf", Stage::Read).with_input(Path::new("/missing.bin").unwrap())
        )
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

#[derive(Debug)]
struct Tagged(&'static str);
struct ByExtension(&'static str);
struct ByMagic(&'static [u8]);
impl Loader for ByExtension {
    type Output = Tagged;
    fn extensions(&self) -> &[&str] {
        std::slice::from_ref(&self.0)
    }
    fn decode(&self, _: &[u8], _: &LoadCx<'_>) -> Result<Tagged, Stage> {
        Ok(Tagged("extension"))
    }
}
impl Loader for ByMagic {
    type Output = Tagged;
    fn extensions(&self) -> &[&str] {
        &["bin"]
    }
    fn sniff(&self, header: &[u8]) -> bool {
        header.starts_with(self.0)
    }
    fn decode(&self, _: &[u8], _: &LoadCx<'_>) -> Result<Tagged, Stage> {
        Ok(Tagged("magic"))
    }
}

#[test]
fn registry_reports_ambiguity_and_absence() {
    let pool = ThreadPool::new(PoolConfig::default().with_workers(1)).unwrap();
    let e = Executor::new(&pool, AsyncConfig::default()).unwrap();
    let files = [
        ("/a.dat", &b"MAGIC"[..]),
        ("/b.BIN", b"plain"),
        ("/c.dat", b"unknown"),
    ];
    let mut vfs = Vfs::default();
    vfs.mount(
        0,
        files
            .iter()
            .map(|(n, b)| (Path::new(n).unwrap(), b.to_vec()))
            .collect::<MemorySource>(),
    );
    let mut s = AssetServer::new(e, vfs, ServerConfig::default());
    s.register(ByExtension("bin"));
    s.register(ByMagic(b"MAGIC"));
    s.register(ByMagic(b"MA"));
    let handles: Vec<_> = files
        .iter()
        .map(|(n, _)| s.load::<Tagged>(n).unwrap())
        .collect();
    let mut batch = vec![];
    while batch.len() < handles.len() {
        batch.extend(wait(|| s.poll_completed()));
    }
    for event in &batch {
        s.apply(event)
    }
    let got: Vec<_> = handles
        .iter()
        .zip(&batch)
        .map(|(h, event)| s.get(h).map(|t| t.0).ok_or(event.error().unwrap().stage()))
        .collect();
    assert_eq!(
        got,
        [
            // Two loaders sniff the header.
            Err(Stage::Validate),
            // Nothing sniffs; three loaders list "bin", compared without case.
            Err(Stage::Validate),
            // No loader at all.
            Err(Stage::Decode),
        ]
    );
}

#[test]
fn registry_selects_single_match() {
    let pool = ThreadPool::new(PoolConfig::default().with_workers(1)).unwrap();
    let e = Executor::new(&pool, AsyncConfig::default()).unwrap();
    let files = [
        ("/a.bin", &b"MAGIC"[..]),
        ("/b.raw", b"plain"),
        ("/c.txt", b"MAGIC"),
    ];
    let mut vfs = Vfs::default();
    vfs.mount(
        0,
        files
            .iter()
            .map(|(n, b)| (Path::new(n).unwrap(), b.to_vec()))
            .collect::<MemorySource>(),
    );
    let mut s = AssetServer::new(e, vfs, ServerConfig::default());
    s.register(ByExtension("raw"));
    s.register(ByMagic(b"MAGIC"));
    let handles: Vec<_> = files
        .iter()
        .map(|(n, _)| s.load::<Tagged>(n).unwrap())
        .collect();
    let mut batch = vec![];
    while batch.len() < handles.len() {
        batch.extend(wait(|| s.poll_completed()));
    }
    for event in &batch {
        assert_eq!(event.error(), None);
        s.apply(event)
    }
    let got: Vec<_> = handles.iter().map(|h| s.get(h).unwrap().0).collect();
    assert_eq!(got, ["magic", "extension", "magic"]);
}

#[test]
fn directory_links_cannot_escape() {
    let base = std::env::temp_dir().join(format!("escape_{}", std::process::id()));
    let (root, outside) = (base.join("project"), base.join("outside"));
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.ttf"), b"OTTO00000000").unwrap();
    fs::write(root.join("inside.ttf"), b"OTTO00000000").unwrap();
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&outside, root.join("link"));
    #[cfg(windows)]
    // A junction needs no privilege, unlike a symbolic link.
    let linked = std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(root.join("link"))
        .arg(&outside)
        .output()
        .and_then(|o| {
            o.status.success().then_some(()).ok_or_else(|| {
                std::io::Error::other(String::from_utf8_lossy(&o.stderr).into_owned())
            })
        });
    let source = DirectorySource::new(&root);
    assert!(source.read(&Path::new("/inside.ttf").unwrap(), 64).is_ok());
    match linked {
        Ok(()) => {
            let secret = Path::new("/link/secret.ttf").unwrap();
            let error = source.read(&secret, 64).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
            assert!(source.metadata(&secret).is_err());
            assert!(source.list(&Path::new("/link").unwrap()).is_err());
        }
        // A platform without links for this user.
        Err(e) => eprintln!("symlink not created: {e}"),
    }
    fs::remove_dir_all(base).unwrap()
}
