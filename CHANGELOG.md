# Changelog

The format is [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), versioning is [SemVer](https://semver.org/).

## [Unreleased]

### Changed

- **Breaking:** `AssetError` reports the requested name, stage and failing input and
  implements `Error`. Public types use named fields, and `ServerConfig` fields are `max_*`.
  Loaders declare extensions and magic bytes. `Image` no longer exposes `png` types.

### Fixed

- glTF files with required extensions fail validation instead of decoding.

### Added

- Design of automatic levels of detail for models (DECISIONS #15, milestone M1b).
- Percent-decoded glTF URIs and a configurable reload probe budget.
- Editor asset server, VFS, static glTF, PNG and font loaders, polling reload and assets_sim.

- M0 (0.0.1) workspace with five library crates, layer and purity checks, Windows and Linux CI.
- Architecture for the editor slice and runtime AS1.

