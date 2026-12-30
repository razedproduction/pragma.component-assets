# pragma.component-assets roadmap

The principle, as in the other components: **a vertical slice before breadth**. M1 is exactly what
the ecosystem's editor-first plan needs (pragma.engine `docs/roadmap.md`, stage E4) and what the
runtime asks for (AS1, issue #1): a directory as a VFS, deterministic asynchronous loads, PNG and
glTF, hot reload. A headless example (`assets_sim`) loads a fixed project from memory and from a
directory with a per-frame hash of completions, and every later milestone is verified on it.

Legend: ✅ done · 🚧 in progress · 📋 planned

| Milestone | Version | Essence | Status |
|---|---|---|---|
| M0 | 0.0.1 | Repository foundation and design | ✅ |
| M1 | 0.1.0 | **Editor slice**: VFS over a directory, the server with request ids and polled completion, handles, loaders, PNG and glTF, hot reload by polling, limits | ✅ (Windows; native Linux and hosted CI unverified) |
| M1b | 0.1.x | Automatic levels of detail for models, optional | 🚧 (in review; the engine part is open) |
| M2 | 0.2.0 | Dependencies and lifetimes: the dependency graph, cascaded reloads, unloading and budgets, cancellation and priorities; JPEG, HDR, KTX2 (uncompressed and BC), font collections | 📋 |
| M3 | 0.3.0 | Asset database for tools: stable ids in `.meta` files, import settings, renames and moves, dependency queries, change events for the editor | 📋 |
| M4 | 0.4.0 | Cooking and packs: processed formats, texture compression, a content-addressed cache, pack archives mounted in the VFS, the player loading packs | 📋 |
| M5 | 0.5.0 | Hardening: fuzzing of every decoder, soak with hot reload, benchmarks and the bench gate, semver | 📋 |
| M6 | 1.0.0 | Stable API, publication | 📋 |

Requirements from other repositories: runtime AS1 (issue #1) is covered by M1. The integration
module `pragma_engine_assets` lives in pragma.engine.

---

## M0 — Foundation and design

- [x] README, DECISIONS #1–#11, roadmap
- [x] Workspace and CI with the siblings' rules; crates `pragma_assets_core` (paths, ids,
      handles, errors, limits; layer 0), `pragma_assets_vfs` (1), `pragma_assets_server` (2),
      `pragma_assets_formats` (decoders; 2), the facade `pragma_assets` (3)
- [x] [Architecture document](architecture.md): the request lifecycle, handles and lifetimes, the loader contract,
      the VFS, determinism and replay

### M0 review notes (2026-12-16)

- [Changes from the design baseline](https://github.com/razedproduction/pragma.component-assets/compare/2b50aea...cc9e45a)
  include the five-crate workspace, layer and purity checks, CI and the architecture.
  A follow-up aligned [contribution rules](../CONTRIBUTING.md) and the changelog with
  sibling components. Formatting and the workspace audit passed again.
  The crates expose no API yet. Runtime AS1 remains in M1.
- Windows checks passed for formatting, Clippy, tests and docs (including MSRV tests
  and docs), the workspace audit and cargo-deny. There were zero tests and zero
  unsafe blocks. Cargo-deny warned about unused license allowances.
  Linux was cross-checked with cargo check only. Native Linux and hosted CI were
  unverified at handoff.
- Before M1, review [the architecture](architecture.md). Can both layer-2 crates
  share the loader contract through core? Does each accepted request keep its own
  ID when work is shared? Check how incomplete reads affect the hash under
  DECISIONS #2 and which frame receives each completion during replay.

## M1 — Editor slice (0.1.0)

Stage E4 of the editor-first plan; runtime AS1.

- [x] Paths: normalization, validation, no escape from a mount (DECISIONS #4, #13)
- [x] VFS: mounts with priorities; `DirectorySource`, `MemorySource`; read, list, metadata on the
      executor's blocking pool
- [x] `AssetServer`: `load::<T>(path)` → `Handle<T>` with a `RequestId` in request order;
      deduplication of the same path; `poll_completed` (data, ordered by id, never blocking);
      `get(&handle)`; strong and weak handles with reference counts
- [x] Loader registry by extension and magic bytes (DECISIONS #7, #13); `LoadCx` with dependency loads
- [x] Decoders: PNG → `Image` (8 and 16 bit, sRGB flag); glTF 2.0 (`.gltf` with external buffers
      and `.glb`) → `GltfScene` with `MeshData` (positions, normals, tangents, UVs, colors,
      indices), `Material` (metallic-roughness factors and texture references) and the node tree;
      textures as dependency loads; font files → `FontBytes`
- [x] Limits in `ServerConfig` for every decoder (DECISIONS #8); typed `AssetError` with the path
      and the stage (read, decode, validate)
- [x] Content hash (BLAKE3) on every completion
- [x] Hot reload by polling (DECISIONS #6): watched files of loaded assets, `poll_reloads` as data,
      the previous version kept on a failed reload
- [x] `assets_sim`: a fixed project from memory and from a directory; the hash of completions
      equal on 1 and N workers when applied by request id
- [x] Tests: path validation against an oracle (proptest); dedup and reference counts; a failed
      reload keeps the old data; limits reject oversized inputs; decoders on the glTF sample models
      and the PNG suite

**Done when:** pragma.engine's `sandbox` loads a glTF model with PNG textures from a project
directory without stalling a frame, and editing the PNG on disk updates it within a second.

### M1 review notes (2026-12-16)

- [bb1e0c3 through d860444](https://github.com/razedproduction/pragma.component-assets/compare/bb1e0c3...d860444)
  introduces the five public crates' first API. Core owns the loader trait. Each accepted
  request gets an ID, including duplicates. Completion and publication are distinct.
  Hashes frame each source with a little-endian u64 length. A missing required read
  leaves the digest unavailable. Textures have their own caller-ordered IDs.
- Windows passed fmt, strict all-target Clippy, workspace tests, rustdoc, 1.88 targets
  and doctests, audit (zero unsafe), deny and assets_sim. One recorded frame-2 batch
  of three requests matched on directory and memory mounts with one and four workers.
  Fixtures passed for Khronos Box GLB and BoxTextured glTF plus 15 baseline PNGSuite
  files (image-png 6f79aaa). Native Linux and hosted CI remain unverified.
- Review containment under concurrent directory swaps. Canonicalization rejects static
  escapes but assumes the host controls directory topology during open. Mounts overlay
  the virtual root. The loader contract separates direct buffer discovery from decode.
  Texture loads use the facade or host after scene publication. Buffer-only edits are
  not separate watcher targets. The watcher probes up to 16 new slots per poll.
- Review budget accounting for parser temporaries, node/material storage and concurrent
  jobs. The static triangle subset excludes sparse accessors, embedded images, data URIs,
  required extensions and percent-encoded names. No general replay scheduler or fuzz
  campaign was exercised. Should the host schedule all image handles automatically,
  and should incomplete dependency reads identify the failed input separately?

- [Engine sandbox c0c145d](https://github.com/razedproduction/pragma.engine/commit/c0c145d7230778e9102fde83668dc53724cae0c1)
  pins d860444. The test-only follow-up 7f131cd covers incomplete hashes and hostile names.
  In a Windows debug capture, BoxTextured reached the renderer on frame 3 and the edited
  PNG on frame 6. The readback of capture 7 showed the replacement after 537 ms. No
  skips or faults in 12 frames. With the demo writer saturated, readback exceeded a
  second although the renderer command took 351 ms from edit. See the E4 record.

### M1 gap closure (2026-12-16)

- [128865f through eb7c621](https://github.com/razedproduction/pragma.component-assets/compare/128865f...eb7c621)
  closes the four open M1 items. Breaking for every crate (DECISIONS #13). `AssetError` is
  a struct with the requested name, the stage and the failing input, plus `Display` and
  `Error`. `LoadCx`, handles, `Vfs` and sources have named fields and constructors.
  `ServerConfig` fields are `max_*`, and the per-poll probe budget is configurable.
  Loaders declare extensions and an optional sniff. The server picks one sniffing loader,
  else one by extension. `Image` uses its own `ColorType` and `BitDepth`. Materials name
  their five maps. glTF URIs are percent-decoded. Required extensions were reported as
  `Decode` by the gltf crate's validation and are now `Validate` before it.
- Tests added: a token-oracle proptest for normalization, loader selection and ambiguity,
  a junction escape on Windows (a symlink on Unix), and generated PNG, font, glTF and GLB
  inputs with fifteen schema and limit violations. Windows passed fmt, strict Clippy,
  workspace tests, rustdoc, 1.88 all-target and doc tests, audit, deny, assets_sim on one
  and four workers over memory and directory, and the local Box, BoxTextured and 15
  PNGSuite corpus. Native Linux and hosted CI remain unverified.
- Engine check with the local checkout through a temporary `--config patch`, nothing
  committed: the sandbox adapter builds on the new API without `png`, engine tests pass.
  A debug sandbox run with BoxTextured from a project directory showed the model on
  frame 3. Replacing the PNG gave a replacement upload command on frame 7, 419 ms after
  the write, in 400 frames with no skips or faults and one render warning. This times
  the command, not a capture readback.
- Deferred to M2 and listed there: data URIs, images in buffer views (most downloaded
  GLB files embed textures), sparse accessors, skinning attributes. Only Box and
  BoxTextured from the Khronos sample models were run, the rest of the corpus was not.
- Review questions: is containment by canonicalization at open time acceptable until
  handle-based checks exist? Should embedded GLB textures move into M1 for the editor?
  Should `ServerConfig` become `#[non_exhaustive]` with a builder before 0.1.0?

## M1b — Automatic levels of detail (0.1.x)

Design: architecture, "Automatic levels of detail", DECISIONS #15 to #20. Needs only the mesh data of M1. The
renderer draws levels from its stage M3c on.

- [x] `pragma_assets_mesh`: simplification by quadric error with normals, texture coordinates and skin
      weights; borders, seams and hard edges; an error for each level
- [x] `LodImport` for model loading: off, on, or above a number of triangles; levels, targets and the largest
      error; levels made by an artist win
- [x] Background work with cancellation and limits; counters of what was made, skipped and how long it took
- [ ] In pragma.engine: conversion to the renderer's levels, with sizes from the error
- [x] Tests: closed meshes stay closed, no triangle turned over, the error against a measured distance, equal
      bytes on 1 and N workers, broken and hostile meshes; fuzzing with M5
- [x] The Utah teapot, Suzanne and models with seams, hard edges and skins, side by side with the original
      at the size where each level begins

**Done when** a model without levels, loaded with the option on, is drawn with fewer triangles far away and
nobody sees the change at the default settings, and a model that cannot be simplified still loads.

### M1b review record (2026-12-24)

**Changes**: [c44d457 through codex/assets-m1b-lods](https://github.com/razedproduction/pragma.component-assets/compare/c44d457...codex/assets-m1b-lods).
A new crate `pragma_assets_mesh`, options, counters and cancellation in core and server, `LodImport` in
formats (one new file, one call in the decoder). No new dependency in the libraries.

**API impact**: additions, and two breaking new fields: `GltfScene::lods` and
`ServerConfig::max_working_bytes`, for code that names every field. `load` and its hashes are unchanged.
Loaders written elsewhere compile unchanged; they refuse options until they implement `accepts`.

**Checks** (Linux x86-64): fmt, strict Clippy, workspace tests, rustdoc, 1.88 all-target and
doc tests, the audit (it warns only of the two C layers accepted in #12) and cargo-deny passed. The tests of
levels also pass in release, with the same pinned digests of all levels of two models. Windows was only
type-checked by cross-compiling: **equal bytes on Windows are expected, not verified**, until hosted CI runs the
pinned digests there. No fuzzing (M5).

- Properties on random surfaces and the models: closed stays closed, no turned or degenerate triangle, valid
  indices, fewer triangles and no smaller error at each level, bounds within the original's, shared borders equal in
  both primitives, equal bytes in repeated runs and on 1 and 4 workers through the server.
- Hostile meshes: NaN, infinities, empty, isolated vertices, duplicate and degenerate triangles, non-manifold
  edges, huge coordinates, fans of 20,000 triangles, limits. Typed errors or a chain, no panic.
- Server: options as part of the asset, one job for equal requests, hot reload with options, refused options,
  counters, a running load ended by dropping the server.

**The error against a measurement**: distances sampled independently in both directions (4,000 points and all
vertices, seven models) were at most 1.06 times the estimated error, and often well below. The average deviation of
color can exceed it more: 1.6 times on a flat painted sheet reduced to 4 triangles.

**Time and memory** (one thread of an Intel Xeon at 2.60 GHz, virtual machine with 4 cores, 15 GiB, Linux, rustc
1.99 release, default settings, median; memory is the peak over that of the input):

| Mesh | Triangles | Time | Memory |
|---|---|---|---|
| sphere with normals and texture coordinates | 4,970 | 24 ms | 2 MiB |
| | 50,176 | 0.39 s | 20 MiB |
| | 499,142 | 4.5 s | 195 MiB |
| the same with skin weights | 4,900 | 29 ms | 3 MiB |
| | 50,176 | 0.35 s | 30 MiB |
| | 501,264 | 4.1 s | 292 MiB |

**How the levels look**. `lod_images` draws each level beside the original at the size where the level begins, on
the CPU with 16 samples per pixel. All sheets were looked at.

| Model | Triangles, then levels | Begin below (pixels) |
|---|---|---|
| Utah teapot | 9,120: 2,280 / 570 / 142 | 110 / 39 / 20 |
| Suzanne | 3,936: 984 / 246 / 106 | 58 / 28 / 20 |
| Globe, a texture seam | 9,216: 2,256 / 564 / 140 / 54 | 293 / 122 / 32 / 20 |
| Crate, hard edges | 3,072: 768 / 192 / 48 / 20 | any / 31 / 20 / 20 |
| Arm, skin weights | 11,520: 2,856 / 714 / 178 / 44 | 784 / 198 / 50 / 20 |
| Ball, two materials | 9,216: 2,256 / 564 / 140 / 56 | 293 / 84 / 25 / 20 |
| Terrain, colors | 8,192: 2,048 / 512 / 128 / 32 | 517 / 163 / 55 / 21 |

- Levels that begin above about 50 pixels look the same as the original at that size. Enlarged, single pixels differ
  along outlines, and the terrain's third level (55 pixels) is slightly smoother.
- Levels that begin at 20 to 40 pixels **can be told apart when enlarged**, those at 20 clearly: outlines have
  fewer corners, Suzanne's chin gets narrow, the gap at the teapot's lid is much wider and its handle
  thinner, the sunk panels of the crate are gone, and the terrain's painted path is smeared. At true size
  the objects are blobs of 10 to 20 pixels; a change at once may be noticed, most on the teapot.
- In Suzanne's coarser levels the thin ear passes through itself, which leaves one or two wrong pixels.
- No holes along material borders, seams or hard edges, and no triangle faces against its normals.

"Nobody sees the change" is therefore met for the first levels, arguable for the last, and not yet judged in the
renderer with its cross-fade.

**Bugs found and fixed on the way**, all in the new crate. With a test of their own: triangles that faced against
their shading normals, tangents of a mirrored side joined with the other hand, and time growing with the
square of the triangles around one vertex. Found in the images and tables, and held only by the pinned digests
or not at all: seams that appeared on smooth surfaces, and far too large an error at tiny patches such as a pole.
No bug was found in the existing crates.

**Gaps**

- `MeshData` has no joints and weights yet. The simplifier takes them and is tested with them, but a skinned glTF
  file gets levels only after that work lands: `From<&MeshData> for PartRef` and `mesh_data` in `lods.rs` are the
  two places to extend, and the budget there counts them by itself.
- The known limits listed in the architecture: only bitwise equal positions weld, pieces are not joined,
  a surface may pass through itself, the error holds for the rest pose.
- `MSFT_lod` is respected but not read (DECISIONS #20).
- Levels are made anew at each load until the cache of M4. The jobs take no more than one worker per model, but
  several large models at once can occupy all of them and `max_working_bytes` each.
- Dropping a handle does not cancel its load; only dropping the server does. Loaded assets are not unloaded yet, so
  every different `LodImport` used with a path keeps its own copy and place in `capacity` (both M2).

**What pragma.engine has to do** (open): load models with `LodImport` as the project chooses, and convert.
`with_lods` wants fewer triangles and a smaller size at each level, which `primitive` guarantees:

```rust
for (m, primitives) in scene.meshes.iter().enumerate() {
    for (i, primitive) in primitives.iter().enumerate() {
        let levels = scene.lods.get(m).map(|l| l.primitive(i, primitive, 1.0));
        let levels = levels.into_iter().flatten();
        let levels = levels.map(|(size, data)| MeshLod::new(convert(data)).below(size));
        let mesh = convert(primitive).with_lods(levels.collect());
        // One object per primitive, with its material, as today.
    }
}
```

The renderer returns to a finer level only at 1.25 times the size, so the difference can reach 1.25 pixels on the
way closer. Pass `1.0 / 1.25` to stay below one pixel at all times.

**Questions for the owner**

1. Keep the largest error at 0.05? At 0.03 the last level would begin near 33 pixels instead of 20: less visible, but
   more triangles far away. Proposal: keep it, and judge again in the renderer.
2. One pixel, or `1 / 1.25`? Proposal: one pixel; the cross-fade hides the rest.
3. Which default should the engine use for models that players bring? Proposal: `Above` 2,000 triangles.
4. Is a check against surfaces passing through themselves worth its time? Proposal: only if real models show it.
5. Read `MSFT_lod`? Proposal: with M2, when a real file is at hand.

### M1b acceptance on Windows (2026-12-24)

Windows 10, 8 logical cores, at `2ee873c`. The coordinator read the simplifier, the chain, the sizes, `LodImport` and the changes of the
server, skimmed the tests, and found no error. Finite values are checked by the glTF loader anyway, so asking for levels fails
no file that loads without them.

- **Tests**: 62 passed, 0 failed, 1 ignored. **Equal bytes on Windows and Linux are verified** for all levels of the teapot and
  Suzanne (`equal_bytes_everywhere`). The generated globe and ball differ in the table above (110 instead of 122 pixels for the globe's
  second level): their input comes from `sin` and `cos` of the platform, so the models themselves are not the same.
- **Time**, one thread: 5,000 triangles 47 ms, 50,000 0.6 s, 500,000 6.5 s. Memory is not measured on Windows.
- **Look**, seen by the coordinator for the teapot, Suzanne and the two materials: as described above. The first two levels cannot be told from the original
  at their size. The last level of the teapot has a gap at the lid that shows its inside when enlarged. The border of the
  materials stays closed.

**The review's questions, the coordinator's proposals** until the owner decides otherwise: those of the review. The largest error is to be judged again in the renderer.

## M2 — Dependencies and lifetimes (0.2.0)

- [ ] The dependency graph: a reload of a texture reloads the materials and scenes that use it,
      in dependency order, at one frame boundary
- [ ] Unloading when the last strong handle drops, with a grace period; memory budgets per asset
      type with LRU eviction of unreferenced assets and counters
- [ ] Cancellation of requests no longer needed; priorities (visible first)
- [ ] Decoders: JPEG (`zune-jpeg`), Radiance HDR, KTX2 with uncompressed and BC payloads (no
      Basis Universal transcoding), glTF extensions used by the renderer (texture transform,
      emissive strength), font collections
- [ ] glTF beyond the M1 static subset: data URIs, images in buffer views (textures embedded
      in `.glb`), sparse accessors, skinning attributes for animation
- [ ] A whole character from one `.glb` (owner, 2026-12-30, DECISIONS #21): skins (joints, weights, inverse bind matrices, more
      than four weights for a vertex), morph targets with their names and default weights, animation clips of joints and
      morph weights, vertex colors. All as neutral data that names no type of the renderer or of the animation
- [ ] The material extensions that the renderer has a use for: clear coat, sheen, anisotropy, specular, IOR, transmission and
      thickness, unlit. An extension that is not read is **named in the report** with the material that asked for it, and
      nothing is dropped in silence; a *required* one that is not known stays an error
- [ ] VRM 0.0 and 1.0 as an optional loader of its own, on the same data: names of the human bones, expressions, and the
      permissions written in the file, which the tools show
- [ ] Checked with the skinned and morphing models of the Khronos samples, and by hand with characters from
      [Humanoit](https://github.com/azakhary/humanoit), Blender and Mixamo. Characters of others are not put into the
      repository: their terms are for who uses them
- [ ] Load statistics in a report (bytes read, decode time, failures by stage)

## M3 — Asset database for tools (0.3.0)

What the editor needs once it edits projects (editor M2).

- [ ] Stable asset ids in `.meta` sidecar files (DECISIONS #10), created on first sight; scenes
      reference ids
- [ ] Import settings per asset in the `.meta` file (sRGB, mip generation, mesh scale and axes,
      levels of detail), versioned
- [ ] Rename and move tracking (by id), missing and orphaned `.meta` detection
- [ ] Dependency queries (what uses this texture, what does this scene need)
- [ ] Change events for the editor's asset browser, as data

## M4 — Cooking and packs (0.4.0)

- [ ] Processed formats: binary meshes with their levels of detail, ready for the renderer's upload, textures with mips
- [ ] Texture compression to BC (and ASTC later), own encoder or a pure-Rust crate that passes the
      audit
- [ ] A content-addressed cache of processed outputs keyed by source hash and import settings
- [ ] Pack archives: an index plus aligned blobs, mounted as a VFS source; integrity hashes
- [ ] `pragma-player` (pragma.engine) loads packs instead of a project directory

## M5 — Hardening (0.5.0)

- [ ] cargo-fuzz for every decoder, the pack index and `.meta` files
- [ ] Soak: hours of loads, unloads and hot reloads; memory does not grow
- [ ] Benchmarks (load throughput, many small files, large glTF) and the bench gate;
      `cargo semver-checks`

## M6 — 1.0.0

- [ ] API review; every public item documented with an example; publication

## Out of scope

GPU uploads and GPU formats' use (pragma.component-renderer), font parsing and glyphs
(pragma.component-ui), audio codecs and streaming (pragma_audio_assets), scene formats and
prefabs (pragma.component-runtime), the asset browser UI (pragma.component-editor), networking and
downloadable content delivery (DECISIONS #1).
