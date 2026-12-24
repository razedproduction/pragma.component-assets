//! Levels of detail as an option of a request: through the loader and through the server.
// clippy.toml allows unwrap in `#[test]` functions; the shared fixtures below are not.
#![allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]
use pragma_assets::*;
use pragma_core::{
    jobs::{PoolConfig, ThreadPool},
    tasks::{AsyncConfig, Executor},
};
use std::{
    collections::BTreeSet,
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};

fn path(name: &str) -> Path {
    Path::new(name).unwrap()
}

/// A wavy sheet of `side` by `side` squares as a `.glb` with one mesh, whose left and right
/// halves are primitives with a material each. They share the positions of the middle column.
fn sheet(side: u32, height: f32, root: &str) -> Vec<u8> {
    let mut bin: Vec<u8> = vec![];
    let across = side / 2 + 1;
    for half in 0..2 {
        for y in 0..=side {
            for x in 0..across {
                let (x, y) = ((x + half * (side / 2)) as f32, y as f32);
                let z = height * (x * (side as f32 - x) + y * (side as f32 - y));
                bin.extend([x, y, z].iter().flat_map(|v| v.to_le_bytes()));
            }
        }
    }
    let vertices = across * (side + 1);
    let positions = bin.len();
    let mut triangles = 0;
    for y in 0..side {
        for x in 0..across - 1 {
            let a = y * across + x;
            let b = a + across;
            for i in [a, a + 1, b + 1, a, b + 1, b] {
                bin.extend(i.to_le_bytes());
            }
            triangles += 2;
        }
    }
    let (indices, half, total) = (triangles * 12, positions / 2, bin.len());
    let mut json = format!(
        r#"{{"asset": {{"version": "2.0"}}, {root}
        "buffers": [{{"byteLength": {total}}}],
        "bufferViews": [
          {{"buffer": 0, "byteLength": {half}}},
          {{"buffer": 0, "byteOffset": {half}, "byteLength": {half}}},
          {{"buffer": 0, "byteOffset": {positions}, "byteLength": {indices}}}],
        "accessors": [
          {{"bufferView": 0, "componentType": 5126, "count": {vertices}, "type": "VEC3",
            "min": [0, 0, 0], "max": [1, 1, 1]}},
          {{"bufferView": 1, "componentType": 5126, "count": {vertices}, "type": "VEC3",
            "min": [0, 0, 0], "max": [1, 1, 1]}},
          {{"bufferView": 2, "componentType": 5125, "count": {count}, "type": "SCALAR"}}],
        "materials": [{{}}, {{}}],
        "meshes": [{{"primitives": [
          {{"attributes": {{"POSITION": 0}}, "indices": 2, "material": 0}},
          {{"attributes": {{"POSITION": 1}}, "indices": 2, "material": 1}}]}}],
        "nodes": [{{"mesh": 0}}], "scenes": [{{"nodes": [0]}}]}}"#,
        count = triangles * 3,
    )
    .into_bytes();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut glb = b"glTF".to_vec();
    let all = 12 + 8 + json.len() + 8 + bin.len();
    for word in [2, all as u32, json.len() as u32, 0x4E4F_534A] {
        glb.extend(word.to_le_bytes());
    }
    glb.extend(json);
    for word in [bin.len() as u32, 0x004E_4942] {
        glb.extend(word.to_le_bytes());
    }
    glb.extend(bin);
    glb
}

fn decode(
    bytes: &[u8],
    config: &ServerConfig,
    options: LodImport,
) -> (Result<GltfScene, Stage>, Vec<(&'static str, u64)>) {
    let (p, counters) = (path("/sheet.glb"), Counters::default());
    let cx = LoadCx::new(&p, config, &[]);
    let cx = cx.with_options(&options).with_counters(&counters);
    let scene = Gltf.decode(bytes, &cx);
    let mut counts = counters.into_map();
    counts.remove("lods.time_us");
    counts.retain(|_, n| *n > 0);
    (scene, counts.into_iter().collect())
}

fn on() -> LodImport {
    LodImport::On(LodSettings::default())
}

#[test]
fn levels_of_a_mesh_with_two_materials() {
    let (bytes, config) = (sheet(32, 0.01, ""), ServerConfig::default());
    let p = path("/sheet.glb");
    let plain = Gltf.decode(&bytes, &LoadCx::new(&p, &config, &[])).unwrap();
    assert!(plain.lods.is_empty());
    assert_eq!(
        decode(&bytes, &config, LodImport::Off),
        (Ok(plain.clone()), vec![])
    );

    let (scene, counts) = decode(&bytes, &config, on());
    let scene = scene.unwrap();
    assert_eq!(scene.meshes, plain.meshes);
    assert_eq!(scene.lods.len(), 1);
    let lods = &scene.lods[0];
    assert!(lods.levels.len() >= 2, "{:?}", lods.end);
    let levels = lods.levels.len() as u64;
    assert_eq!(counts, [("lods.levels", levels), ("lods.meshes", 1)]);

    // The halves touch along x = 16 in every level: the same places on both sides.
    let middle = |mesh: &MeshData| -> BTreeSet<[u32; 3]> {
        let used = mesh.indices.iter().map(|&i| mesh.positions[i as usize]);
        used.filter(|p| p[0] == 16.0)
            .map(|p| p.map(f32::to_bits))
            .collect()
    };
    let mut before = (2048, 0.0);
    for level in &lods.levels {
        assert!(level.triangles < before.0 && level.error >= before.1);
        before = (level.triangles, level.error);
        let [left, right] = &level.primitives[..] else {
            panic!("two primitives")
        };
        assert_eq!((left.material, right.material), (Some(0), Some(1)));
        assert!(!middle(left).is_empty());
        assert_eq!(middle(left), middle(right));
        assert_eq!(
            level.triangles * 3,
            left.indices.len() + right.indices.len()
        );
    }

    // What a renderer needs for each primitive.
    for (i, primitive) in scene.meshes[0].iter().enumerate() {
        let levels = lods.primitive(i, primitive, 1.0);
        assert_eq!(levels.len(), lods.levels.len());
        let mut before = (f32::INFINITY, primitive.indices.len());
        for (size, data) in levels {
            assert!(size > 0.0 && size < before.0 && data.indices.len() < before.1);
            before = (size, data.indices.len());
        }
        assert!(lods.primitive(i, primitive, 0.0).is_empty());
    }
    assert!(lods.primitive(2, &scene.meshes[0][0], 1.0).is_empty());
}

#[test]
fn meshes_without_levels_still_load() {
    let (bytes, config) = (sheet(32, 0.01, ""), ServerConfig::default());
    let plain = decode(&bytes, &config, LodImport::Off).0.unwrap();
    let above = |triangles| LodImport::Above {
        triangles,
        settings: LodSettings::default(),
    };
    let authored = sheet(32, 0.01, r#""extensionsUsed": ["MSFT_lod"],"#);
    let tiny = sheet(2, 0.1, "");
    let little_memory = ServerConfig {
        max_working_bytes: 100_000,
        ..config
    };
    // As many vertices as the model has.
    let no_room = ServerConfig {
        max_vertices: 2 * 17 * 33,
        ..config
    };
    for (what, bytes, config, options, end, counter) in [
        (
            "small",
            &bytes,
            config,
            above(2048),
            LodEnd::Small,
            "lods.skipped.small",
        ),
        (
            "authored",
            &authored,
            config,
            on(),
            LodEnd::Authored,
            "lods.skipped.authored",
        ),
        (
            "shape",
            &tiny,
            config,
            LodImport::On(LodSettings {
                max_error: 1e-6,
                ..LodSettings::default()
            }),
            LodEnd::Error,
            "lods.skipped.shape",
        ),
        (
            "memory",
            &bytes,
            little_memory,
            on(),
            LodEnd::Limit,
            "lods.skipped.limit",
        ),
        (
            "vertices",
            &bytes,
            no_room,
            on(),
            LodEnd::Limit,
            "lods.skipped.limit",
        ),
    ] {
        let (scene, counts) = decode(bytes, &config, options);
        let scene = scene.unwrap();
        assert_eq!(
            scene.lods,
            [MeshLods {
                levels: vec![],
                end
            }],
            "{what}"
        );
        assert_eq!(counts, [(counter, 1)], "{what}");
        if what != "shape" {
            assert_eq!(scene.meshes, plain.meshes, "{what}");
        }
    }
    let (scene, _) = decode(&bytes, &config, above(2047));
    assert!(!scene.unwrap().lods[0].levels.is_empty());
}

#[test]
fn a_cancelled_decode_ends() {
    let (bytes, config, p) = (sheet(32, 0.01, ""), ServerConfig::default(), path("/a.glb"));
    let (flag, options) = (AtomicBool::new(true), on());
    let cx = LoadCx::new(&p, &config, &[]);
    let cx = cx.with_options(&options).with_cancel(&flag);
    assert_eq!(Gltf.decode(&bytes, &cx), Err(Stage::Busy));
}

/// The pool comes along: dropping it ends all work.
fn server(workers: usize, source: impl Source + 'static) -> (ThreadPool, AssetServer) {
    let pool = ThreadPool::new(PoolConfig::default().with_workers(workers)).unwrap();
    let executor = Executor::new(&pool, AsyncConfig::default()).unwrap();
    let mut vfs = Vfs::default();
    vfs.mount(0, source);
    let config = ServerConfig {
        watch_interval: Duration::ZERO,
        ..Default::default()
    };
    let mut server = AssetServer::new(executor, vfs, config);
    builtins(&mut server);
    (pool, server)
}

/// Waits for `n` events, applies them in order and returns them.
fn settle(server: &mut AssetServer, n: usize) -> Vec<Completion> {
    let start = Instant::now();
    let mut batch = vec![];
    while batch.len() < n {
        batch.extend(server.poll_completed());
        batch.extend(server.poll_reloads());
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::yield_now();
    }
    batch.sort_by_key(Completion::id);
    batch.iter().for_each(|event| {
        server.apply(event);
    });
    batch
}

#[test]
fn options_are_part_of_the_asset() {
    let (_pool, mut server) = server(
        2,
        MemorySource::from_iter([(path("/a.glb"), sheet(16, 0.02, ""))]),
    );
    let plain = server.load::<GltfScene>("/a.glb").unwrap();
    let off = server
        .load_with::<GltfScene>("/a.glb", LodImport::Off)
        .unwrap();
    let levels = server.load_with::<GltfScene>("/a.glb", on()).unwrap();
    let same = server.load_with::<GltfScene>("/a.glb", on()).unwrap();
    let one = LodSettings {
        levels: 1,
        ..Default::default()
    };
    let one = server
        .load_with::<GltfScene>("/a.glb", LodImport::On(one))
        .unwrap();
    assert_eq!((plain.count(), levels.count(), one.count()), (2, 2, 1));

    let batch = settle(&mut server, 5);
    assert!(
        batch
            .iter()
            .all(|e| e.error().is_none() && e.path().name() == "/a.glb")
    );
    let hashes: Vec<_> = batch.iter().map(|e| e.hash().unwrap()).collect();
    assert_eq!(hashes[0], hashes[1]);
    assert_eq!(hashes[2], hashes[3]);
    let distinct: BTreeSet<_> = hashes.iter().collect();
    assert_eq!(distinct.len(), 3);

    assert!(server.get(&plain).unwrap().lods.is_empty());
    assert!(server.get(&off).unwrap().lods.is_empty());
    assert_eq!(server.get(&one).unwrap().lods[0].levels.len(), 1);
    let made = server.get(&levels).unwrap().lods[0].levels.len();
    assert!(made > 1);
    assert!(Arc::ptr_eq(
        &server.get(&levels).unwrap(),
        &server.get(&same).unwrap()
    ));

    // Each load counts once, however many asked for it.
    assert!(batch[0].counters().is_empty());
    assert_eq!(batch[2].counters().get("lods.levels"), Some(&(made as u64)));
    assert_eq!(
        server.counters().get("lods.levels"),
        Some(&(made as u64 + 1))
    );
    assert_eq!(server.counters().get("lods.meshes"), Some(&2));
    assert!(server.counters().contains_key("lods.time_us"));
}

#[test]
fn refused_requests() {
    let (_pool, mut server) = server(
        1,
        MemorySource::from_iter([(path("/a.glb"), sheet(4, 0.1, ""))]),
    );
    let bad = LodImport::On(LodSettings {
        ratio: f32::NAN,
        ..Default::default()
    });
    let refused = server.load_with::<GltfScene>("/a.glb", bad).unwrap_err();
    assert_eq!(refused.stage(), Stage::Validate);
    // A loader that knows no such options.
    assert!(server.load_with::<Image>("/a.png", on()).is_err());
    // One type per path, whatever the options.
    let _levels = server.load_with::<GltfScene>("/a.glb", on()).unwrap();
    assert!(server.load::<Image>("/a.glb").is_err());
    assert!(server.load::<GltfScene>("/a.glb").is_ok());
}

#[test]
fn hot_reload_keeps_the_options() {
    let root = std::env::temp_dir().join(format!("lods_{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let write = |bytes: Vec<u8>| {
        // In one step: the watcher must not see half a file.
        std::fs::write(root.join("a.tmp"), bytes).unwrap();
        std::fs::rename(root.join("a.tmp"), root.join("a.glb")).unwrap();
    };
    write(sheet(16, 0.02, ""));
    let (_pool, mut server) = server(2, DirectorySource::new(&root));
    let plain = server.load::<GltfScene>("/a.glb").unwrap();
    let levels = server.load_with::<GltfScene>("/a.glb", on()).unwrap();
    let first = settle(&mut server, 2);

    write(sheet(24, 0.02, ""));
    let second = settle(&mut server, 2);
    for (old, new) in first.iter().zip(&second) {
        assert_eq!((new.id(), new.error()), (old.id(), None));
        assert_ne!(new.hash(), old.hash());
    }
    assert_ne!(second[0].hash(), second[1].hash());
    let (plain, levels) = (server.get(&plain).unwrap(), server.get(&levels).unwrap());
    assert_eq!(plain.meshes[0][0].positions.len(), 13 * 25);
    assert_eq!(plain.meshes, levels.meshes);
    assert!(plain.lods.is_empty());
    assert!(!levels.lods[0].levels.is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn equal_scenes_on_any_number_of_workers() {
    let run = |workers| {
        let files = (0..12u8).map(|i| {
            let name = path(&format!("/{i}.glb"));
            (name, sheet(16 + 4 * u32::from(i), 0.01, ""))
        });
        let (_pool, mut server) = server(workers, MemorySource::from_iter(files));
        let handles: Vec<_> = (0..12)
            .map(|i| {
                server
                    .load_with::<GltfScene>(&format!("/{i}.glb"), on())
                    .unwrap()
            })
            .collect();
        let hashes: Vec<_> = settle(&mut server, 12)
            .iter()
            .map(Completion::hash)
            .collect();
        let scenes: Vec<_> = handles.iter().map(|h| server.get(h).unwrap()).collect();
        (hashes, scenes)
    };
    let one = run(1);
    assert!(one.1.iter().all(|s| !s.lods[0].levels.is_empty()));
    for workers in [1, 4] {
        assert_eq!(run(workers), one);
    }
}

/// Works until nobody wants the result.
struct Endless(mpsc::SyncSender<&'static str>);
impl Loader for Endless {
    type Output = ();
    fn extensions(&self) -> &[&str] {
        &["endless"]
    }
    fn decode(&self, _: &[u8], cx: &LoadCx<'_>) -> Result<(), Stage> {
        self.0.send("started").unwrap();
        while !cx.is_cancelled() {
            std::thread::yield_now();
        }
        self.0.send("ended").unwrap();
        Err(Stage::Busy)
    }
}

#[test]
fn dropping_the_server_ends_running_loads() {
    let (sender, receiver) = mpsc::sync_channel(2);
    let (_pool, mut server) = server(1, MemorySource::from_iter([(path("/a.endless"), vec![1])]));
    server.register(Endless(sender));
    let _handle = server.load::<()>("/a.endless").unwrap();
    let wait = Duration::from_secs(20);
    // Loading starts by itself or with the first poll.
    server.poll_completed();
    assert_eq!(receiver.recv_timeout(wait), Ok("started"));
    drop(server);
    assert_eq!(receiver.recv_timeout(wait), Ok("ended"));
}
