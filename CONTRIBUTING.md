# Contributing

Thank you for your interest in contributing to **CellBlit** (`cellblit`).

## Guidelines

1. Keep the renderer primitive-oriented and preserve existing public APIs. Read [`guides/DEVELOPING.md`](guides/DEVELOPING.md) for architecture and test workflows.
2. Requires Rust `1.100` or later (Edition 2024).
3. Run checks before opening a pull request:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

4. Do not introduce `unsafe` outside OS FFI boundaries (`unsafe_code = "deny"`).
5. Follow [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md) and report security issues via [`SECURITY.md`](SECURITY.md).
