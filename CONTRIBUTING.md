# Contributing

Run from the repository root with rustup, Python 3.11+ and cargo-deny.
CI sets both RUSTFLAGS and RUSTDOCFLAGS to `-D warnings`.

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features
cargo doc --locked --workspace --no-deps --all-features
cargo +1.88 test --locked --workspace --all-features --all-targets
cargo +1.88 test --locked --workspace --all-features --doc
python tools/audit_workspace.py .
cargo deny check
```

- Inherit workspace lints and forbid unsafe code at every crate root. Keep the tree pure Rust.
- Avoid panics, unwrap, expect and unchecked indexing in libraries. Use typed
  `#[non_exhaustive]` errors. Check limits before allocating or decoding.
- Depend only on lower [layers](layers.toml). Keep internal versions exact and in lockstep.
  Leave integration with other components to pragma.engine.
- Follow the [decision log](DECISIONS.md), update the roadmap and changelog, and use
  Conventional Commits.
