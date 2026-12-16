# pragma.component-assets

**pragma.component-assets** is the pure-Rust asset system of the pragma ecosystem: a virtual file
system, asynchronous loading on the pragma.core pool, typed handles, dependencies, hot reload and
decoders for images, meshes (glTF) and fonts — for Windows and Linux.

It turns files into **decoded, validated data**. It uploads nothing to the GPU (the renderer
does), parses no fonts (the UI does, from bytes) and runs no loop: the engine polls completed
loads once per frame, so every load enters a frame as data and can be replayed.

## Status

**0.0.1 (M0) complete.** The workspace contains five empty library crates and CI.
The behavior and API below describe the planned M1 editor slice for pragma.engine E4
and [runtime AS1](https://github.com/razedproduction/pragma.component-assets/issues/1).
See the [architecture](docs/architecture.md) and [local checks](CONTRIBUTING.md).

## Place in the stack

```
pragma.engine          pragma_engine_assets: requests from systems, results through FrameInput,
                       decoded data handed to the renderer, the UI and audio
pragma_assets          <- this repository: VFS, server, handles, loaders, decoders, hot reload
pragma_core            the pool and the executor (all I/O and decoding run there)
```

## A sketch (M1)

```rust
use pragma_assets::{AssetServer, DirectorySource, GltfScene, Handle, ServerConfig, Vfs};

let mut vfs = Vfs::new();
vfs.mount("/", DirectorySource::new(project_dir)?)?;
let mut server = AssetServer::new(vfs, executor.clone(), ServerConfig::default())?;

let mesh: Handle<GltfScene> = server.load("/models/crate.gltf")?;   // returns at once, id in request order
// once per frame, in the engine:
for done in server.poll_completed() {                                // data: id, result, content hash
    match done.result { Ok(_) => {}, Err(e) => log_load_error(done.path, e) }
}
for reload in server.poll_reloads() { /* applied at the frame boundary */ }
```

## Design

- [Roadmap](docs/roadmap.md)
- [Decision log](DECISIONS.md)

## Reliability

The ecosystem's rules: pure Rust (no C/C++ compiled into the tree), no panics in the library,
typed `#[non_exhaustive]` errors, limits on every decoder for untrusted files, no threads of its
own, CI on Windows and Linux.

## License

[MIT](LICENSE) © 2026 razed
