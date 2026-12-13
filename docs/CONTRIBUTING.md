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

CI checks formatting, `cargo deny` and `cargo audit` on every pull request. Clippy and the tests (via `cargo nextest`) run on Windows, macOS and Linux for `main` and manual runs.

Changes to documentation only skip the heavy jobs.

## Guidelines

- Branch from `main`, one topic per pull request, describe what and why.
- Code, comments in new files, documentation and commit messages are English. The UI is German until [localization](plan.md).
- `gpui-pre` and `gpui-kit` are pinned together. Bumping them is its own pull request.
- New dependencies must pass `cargo deny check` (licenses in `deny.toml`).
- Never commit tokens or private notes. Report security issues privately via GitHub security advisories.

Contributions are licensed under Apache-2.0.
