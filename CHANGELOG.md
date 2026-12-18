# Changelog

The format is [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), versioning is [SemVer](https://semver.org/).

## [Unreleased]

### Changed

- **Breaking:** `GltfScene` gains `skins` and `animations`, `Node` gains `name`, `skin` and `trs`,
  and `MeshData` gains `joints` and `weights` (DECISIONS #14). Update struct literals accordingly.
  Static scenes keep their matrices and have empty skin and clip lists.

- **Breaking:** `AssetError` reports the requested name, stage and failing input and
  implements `Error`. Public types use named fields, and `ServerConfig` fields are `max_*`.
  Loaders declare extensions and magic bytes. `Image` no longer exposes `png` types.

### Fixed

- glTF files with required extensions fail validation instead of decoding.

### Added

- Percent-decoded glTF URIs and a configurable reload probe budget.
- Editor asset server, VFS, static glTF, PNG and font loaders, polling reload and assets_sim.

- M0 (0.0.1) workspace with five library crates, layer and purity checks, Windows and Linux CI.
- Architecture for the editor slice and runtime AS1.

