# Changelog

The format is [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), versioning is [SemVer](https://semver.org/).

## [Unreleased]

### Changed

- **Breaking:** `GltfScene` has a new field `lods`, `ServerConfig` a new field `max_working_bytes`.
- **Breaking:** `AssetError` reports the requested name, stage and failing input and
  implements `Error`. Public types use named fields, and `ServerConfig` fields are `max_*`.
  Loaders declare extensions and magic bytes. `Image` no longer exposes `png` types.

### Fixed

- glTF files with required extensions fail validation instead of decoding.

### Added

- Design: whole characters from glTF, VRM as an optional loader (DECISIONS #21).
- `pragma_assets_mesh`: makes levels of detail of a triangle mesh by edge collapse with normals,
  texture coordinates, colors and skin weights, with an error for each level and the size on
  screen at which it may be drawn (DECISIONS #16 to #18).
- `LodImport`, an option of loading glTF that fills `GltfScene::lods`. Off by default.
- `AssetServer::load_with` for loads with options, which are part of what an asset is;
  `LoadOptions`, `Loader::accepts`, `ServerConfig::max_working_bytes` (DECISIONS #19).
- Counters of loads: `LoadCx::count`, `Completion::counters`, `AssetServer::counters`.
- `LoadCx::is_cancelled`: a running load can stop when the server is dropped.
- Design of automatic levels of detail for models (DECISIONS #15, milestone M1b).
- Percent-decoded glTF URIs and a configurable reload probe budget.
- Editor asset server, VFS, static glTF, PNG and font loaders, polling reload and assets_sim.

- M0 (0.0.1) workspace with five library crates, layer and purity checks, Windows and Linux CI.
- Architecture for the editor slice and runtime AS1.

