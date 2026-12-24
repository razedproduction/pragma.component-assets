# pragma.component-assets

**pragma.component-assets** is the pure-Rust asset system of the pragma ecosystem: a virtual file
system, asynchronous loading on the pragma.core pool, typed handles, dependencies, hot reload and
decoders for images, meshes (glTF) and fonts — for Windows and Linux.

It turns files into **decoded, validated data**. It uploads nothing to the GPU (the renderer
does), parses no fonts (the UI does, from bytes) and runs no loop: the engine polls completed
loads once per frame, so every load enters a frame as data and can be replayed.

## Status

**0.1.0 (M1) in review.** The editor slice targets pragma.engine E4
and [runtime AS1](https://github.com/razedproduction/pragma.component-assets/issues/1).
See the [architecture](docs/architecture.md) and [local checks](CONTRIBUTING.md).

## Place in the stack

```
pragma.engine          pragma_engine_assets: requests from systems, results through FrameInput,
                       decoded data handed to the renderer, the UI and audio
pragma_assets          <- this repository: VFS, server, handles, loaders, decoders, hot reload
pragma_core            the pool and the executor (all I/O and decoding run there)
```

## Editor slice

Use an existing pragma.core executor. Retain the returned handles and pass the batch
through the host's next frame input. Only the frame consumer calls `apply`.

```rust
use pragma_assets::*;

let mut vfs = Vfs::default();
vfs.mount(0, DirectorySource::new(project_dir));
let mut server = AssetServer::new(executor.clone(), vfs, ServerConfig::default());
builtins(&mut server);
let model = server.load::<GltfScene>("/models/crate.gltf")?;
let mut batch = server.poll_completed();
batch.extend(server.poll_reloads());
batch.sort_by_key(Completion::id);
// On the next frame:
for event in &batch {
    server.apply(event);
}
if let Some(scene) = server.get(&model) {
    // Request once on publication and retain for subsequent texture reloads.
    let handles = textures(&mut server, &scene)?;
}
```

Run `cargo run --locked --example assets_sim` for the one- and four-worker comparison.
The sample corpus test uses an optional local checkout under `target/samples`.
Place Khronos glTF-Sample-Models 2.0 Box/glTF-Binary/Box.glb and the three files from
BoxTextured/glTF there. Clone image-rs/image-png as `suite` under that directory.
Run `cargo test -p pragma_assets --test editor -- --ignored --nocapture`.

## Levels of detail

Models without levels can get them while loading. This is off unless asked for:

```rust
let settings = LodSettings::default(); // 4 levels of a quarter each, error up to 5 % of the size
let model = server.load_with::<GltfScene>("/models/crate.gltf", LodImport::On(settings))?;
// Once it is loaded, for a renderer that draws each primitive as an object:
for (size, level) in scene.lods[mesh].primitive(i, &scene.meshes[mesh][i], 1.0) {
    // Draw `level` while the bounding sphere is less than `size` pixels across.
}
```

A mesh that cannot be simplified loads without levels, and `MeshLods::end` says why. Without the
asset server, call `mesh::build_lods` on plain data. To look at levels of the test models or of
your own settings, and to measure time and memory:

```bash
cargo run --locked --release -p pragma_assets_mesh --example lod_images -- target/lods
cargo run --locked --release -p pragma_assets_mesh --example lod_bench
```

The method, its limits and what it is not good for are in the
[architecture](docs/architecture.md#automatic-levels-of-detail-m1b-decisions-15-to-20).

## Design

- [Roadmap](docs/roadmap.md)
- [Decision log](DECISIONS.md)

## Reliability

The ecosystem's rules: pure Rust (no C/C++ compiled into the tree), no panics in the library,
typed `#[non_exhaustive]` errors, limits on every decoder for untrusted files, no threads of its
own, CI on Windows and Linux.

## License

[MIT](LICENSE) © 2026 razed
