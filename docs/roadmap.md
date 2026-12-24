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
| M1b | 0.1.x | Automatic levels of detail for models, optional | 📋 |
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

Design: architecture, "Automatic levels of detail", DECISIONS #15. Needs only the mesh data of M1. The
renderer draws levels from its stage M3c on.

- [ ] `pragma_assets_mesh`: simplification by quadric error with normals, texture coordinates and skin
      weights; borders, seams and hard edges; an error for each level
- [ ] `LodImport` for model loading: off, on, or above a number of triangles; levels, targets and the largest
      error; levels made by an artist win
- [ ] Background work with cancellation and limits; counters of what was made, skipped and how long it took
- [ ] In pragma.engine: conversion to the renderer's levels, with sizes from the error
- [ ] Tests: closed meshes stay closed, no triangle turned over, the error against a measured distance, equal
      bytes on 1 and N workers, broken and hostile meshes; fuzzing with M5
- [ ] The Utah teapot, Suzanne and models with seams, hard edges and skins, side by side with the original
      at the size where each level begins

**Done when** a model without levels, loaded with the option on, is drawn with fewer triangles far away and
nobody sees the change at the default settings, and a model that cannot be simplified still loads.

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
