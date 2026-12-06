# Contributing

Thanks for helping. Staged is pre-release; open an issue first for anything larger.

## Setup

1. Install [rustup](https://rustup.rs). `rust-toolchain.toml` pins the toolchain (including rustfmt and clippy).
2. Install the GPUI system packages (Linux list in the README, "Build from source").
3. `cargo run` to start, `cargo test` for the windowless test suite.

## Before a pull request

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

CI runs the same checks on Windows, macOS and Linux (tests via `cargo nextest`), plus `cargo deny` and `cargo audit`.

### CI speed

- One job per OS builds once with `--profile ci` (see `Cargo.toml`: dev profile with minimal debug info). Clippy runs first on Linux and the tests reuse its target directory.
- `Swatinem/rust-cache` uses one `shared-key` per OS, keyed by `Cargo.lock` and the pinned toolchain. Only the per-OS test job saves it.
- Faster linkers are set in the workflow only (mold on Linux, rust-lld on Windows), so local builds are unaffected.
- Docs-only changes (`docs/**`, `*.md`, `LICENSE`) skip the heavy jobs; the `ci-ok` job always reports.
- Locally, `cargo nextest run` is optional: `cargo install cargo-nextest --locked`.


## Guidelines

- Branch from `main`, one topic per pull request, describe what and why.
- The UI language is German; code and commit messages are English.
- `gpui` is pinned to a Zed commit. Bumping it is its own pull request.
- New dependencies must pass `cargo deny check` (licenses in `deny.toml`).
- Never commit tokens or private notes. Report security issues privately via GitHub security advisories.

Contributions are licensed under Apache-2.0.
