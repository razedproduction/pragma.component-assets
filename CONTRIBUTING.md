# Contributing

## Before a PR

Run from the repository root with rustup, Python 3.11+ and cargo-deny.
CI sets both RUSTFLAGS and RUSTDOCFLAGS to `-D warnings`.

```bash
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features
cargo doc --locked --workspace --no-deps --all-features
cargo +1.88 test --locked --workspace --all-features --all-targets
cargo +1.88 test --locked --workspace --all-features --doc
python tools/audit_workspace.py .
cargo deny check
```

From M1, verify the same project in memory and on disk with `assets_sim`. Compare completion
hashes on one and several workers after applying results in request order.

## Module contract

1. **Layers**: register each crate in [layers.toml](layers.toml). Depend only on lower layers.
   The server and formats share loader contracts through core (both are layer 2).
2. **Errors**: typed `#[non_exhaustive]` errors, no `unwrap` / `expect` / `panic!` / indexing in
   libraries. Report the path and stage of a failed load. Check limits before allocating.
3. **Tests**: cover invariants and failure paths. Test paths against an oracle, decoders on
   valid and oversized inputs, and reloads with a failed replacement (the old asset survives).
4. **Documentation**: `//!` in each crate root, rustdoc and examples for public APIs.

## Loading

- Use the pragma.core pool and executor for decoding and I/O (DECISIONS #3). No own threads.
- Allocate request ids in request order. Poll completed loads without blocking or waiting for
  earlier requests. The engine records when results enter a frame (DECISIONS #2).
- Return validated data. GPU uploads, font parsing and engine integration belong to the
  renderer, the UI and pragma.engine respectively (DECISIONS #1, #5).

## Dependencies

- Pure Rust only. Check the build tree for `cc` and run the audit before adding a dependency.
  Keep `#![forbid(unsafe_code)]` in every crate (DECISIONS #11).
- Put versions in `[workspace.dependencies]` and use `{ workspace = true }` in crates.
  Keep internal versions exact and in lockstep.
- Record new dependencies and exceptions in [DECISIONS.md](DECISIONS.md).

## Commits

[Conventional Commits](https://www.conventionalcommits.org/): `feat(vfs): ...`,
`fix(server): ...`, `docs: ...`, `ci: ...`. Mark breaking changes with `!`.
Record notable changes under `## [Unreleased]` in `CHANGELOG.md` in the same PR.
Update the [roadmap](docs/roadmap.md) with the milestone's changes and verification results.
