<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
  <img src="assets/logo-light.svg" alt="Staged" width="72" height="72">
</picture>

# Staged

**Stage your thoughts. Commit your work.**

A fast, keyboard-driven desktop notes app with built-in Git sync.<br>
Written in Rust with [GPUI](https://www.gpui.rs).

[![CI](https://github.com/Vinc0739/staged/actions/workflows/ci.yml/badge.svg)](https://github.com/Vinc0739/staged/actions/workflows/ci.yml)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue.svg)](LICENSE)
![Status: pre-release](https://img.shields.io/badge/status-pre--release-orange.svg)
![Platforms](https://img.shields.io/badge/platforms-Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-lightgrey.svg)

[Features](#features) · [Install](#install) · [Quick start](#quick-start) · [Git setup](#git-setup) · [Build](#build-from-source) · [Roadmap](docs/roadmap.md) · [Contributing](#contributing)

</div>

> [!NOTE]
> Staged is **pre-release software**. There are no stable releases yet, features are still moving and your notes folder deserves a backup. The interface is currently **German only**; an English UI is not planned yet.
>
> Staged has **only been tested on Windows 11 so far**. macOS and Linux builds exist in CI, but nobody has run the app there yet; expect rough edges.

<!-- TODO: screenshots in assets/screenshot-light.png and assets/screenshot-dark.png -->
<p align="center"><em>Screenshot placeholder: editor, note tree and history (light and dark)</em></p>

## What it is

Notes are text, and text belongs in version control. Staged stores every note as a plain Markdown file in an ordinary Git repository and shows, per note, what changed, what is saved and what is pending. It uses the real Git vocabulary (commit, push, pull, branch, diff), explains it briefly, and lets you work with Git in the same folder at any time. Nothing is locked in.

## Features

- **Notes as plain files.** Markdown in a normal folder, readable by any editor.
- **Git sync.** Sign in with GitHub or GitLab (or paste a token), pick a repository name, done. Local use works without any account.
- **Automatic commits.** "Automatic" mode commits, pulls (merge, never rebase) and pushes in the background; "Manual" mode collects changes in a review view.
- **Branches, history and diff.** Per-note status, history, comparison of versions, conflict handling that never loses text.
- **Editor.** One continuous text with real blocks, like Notion:
  - **Tables** edited as a grid with spreadsheet formulas (`=SUMME(B2:B9)`), alignment per column, A1 labels on demand.
  - **Formulas** in LaTeX (`$$ … $$`, `\begin{equation}`, `align`, `\[ … \]`): fractions, roots, matrices, `cases`, accents, arrows, `\mathbb`; aligned left, centre or right.
  - **Code** as boxes with syntax colours, language icons, line numbers, tab width, indent guides and matching brackets.
  - A toolbar under the block offers the tools for that block; the "+" below the last block adds one.
  - Outline, find in all notes, tabs, and split view (drag a tab to an edge like in VS Code, a title and close button per pane).
- **Links and icons.** `[[Note]]` links look different from web links and open on click; `:` autocompletes Phosphor icons and emoji.
- **Properties.** Your own properties (room, teacher …) with optional icons for notes and folders, inherited from folders.
- **Themes.** Import and export themes as files; Night Owl, Catppuccin, Dracula and Nord are included, plus your own colours for code and formula blocks.
- **Text colours.** Colour and background of selected text (colour picker with HEX, RGB and HSL). Stored as plain inline HTML in the Markdown: `<span style="color:#RRGGBB">text</span>`, `<span style="background:#RRGGBB">text</span>` or both in one `style`. Only these two properties are recognised; every other tag stays plain text.
- **Command palette.** Every action is searchable (`Ctrl K`).
- **Keyboard first.** Everything is reachable without a mouse; context menu on every object.
- **Trash and recovery.** Deleted notes can be restored; unsaved tabs are backed up when closed.
- **Page types.** Standard Markdown, PDF and PowerPoint documents; Canvas and Draw are planned.

## Install

No stable release yet. Pre-release builds (unsigned) appear on the [Releases](https://github.com/Vinc0739/staged/releases) page once the first tag is published:

| Platform | File | Notes |
| --- | --- | --- |
| Windows | `.zip` or `-setup.exe` | Unsigned: SmartScreen shows a warning ("More info" > "Run anyway"). |
| macOS | `.dmg` (universal) | Unsigned and not notarised yet: right-click > Open on first start. |
| Linux | `.AppImage` or `.tar.gz` | `chmod +x` and run. Needs Vulkan drivers. |

Verify downloads against `SHA256SUMS`. winget, Scoop and Homebrew are planned, see [docs/distribution.md](docs/distribution.md). Until then, [build from source](#build-from-source). Staged calls your system `git` (2.25 or newer), so install Git first.

## Quick start

1. Start Staged. Notes live in the folder set by `files.root` (default `~/Notizen`, override with `STAGED_NOTES_DIR`). It is only created when you write the first note.
2. `Ctrl K` opens the command palette, `Ctrl /` shows all shortcuts.
3. Create a note, write. Tabs, tree and search work as in any editor.
4. Optional: connect Git (next section). The app stays fully usable offline.

## Git setup

Menu **Git > Mit GitHub oder GitLab verbinden...** (also in the palette). Two ways to sign in:

1. **Browser (OAuth device flow).** No local server, no client secret. This needs the client ID of an OAuth app. There is **no registered Staged app yet**; a GitHub App with device flow is planned. Until then register your own OAuth app and set `STAGED_GITHUB_CLIENT_ID` / `STAGED_GITLAB_CLIENT_ID`.
2. **Personal access token.** Paste a token (GitHub: classic, scope `repo`; GitLab: scope `api`). Works today.

Tokens are stored only in the OS keychain, never in settings files, remote URLs or process arguments. Staged never runs `reset --hard`, `clean` or force-push.

## Build from source

Requirements: [rustup](https://rustup.rs) (the pinned toolchain in `rust-toolchain.toml` installs itself), Git, and the GPUI system libraries.

```sh
git clone https://github.com/Vinc0739/staged.git
cd staged
cargo run --release
```

- **Windows:** Visual Studio Build Tools (MSVC, Windows SDK) and CMake.
- **macOS:** Xcode command line tools (`xcode-select --install`) and Xcode's Metal toolchain.
- **Linux (Debian/Ubuntu):**

```sh
sudo apt-get install -y gcc g++ clang cmake pkg-config libasound2-dev libfontconfig-dev \
  libwayland-dev libxkbcommon-x11-dev libxkbcommon-dev libssl-dev libzstd-dev libvulkan-dev \
  libx11-xcb-dev libxcb1-dev libxcb-xkb-dev libdrm-dev libgbm-dev libglib2.0-dev libgit2-dev
```

GPUI is pinned to a Zed commit in `Cargo.toml`; its API changes often. Tests run without a window or GPU: `cargo test`.

## Configuration and shortcuts

Settings live in the app (Settings dialog) and in `.staged/settings.toml` in the notes folder. All shortcuts can be changed; defaults:

| Action | Key |
| --- | --- |
| Command palette | `Ctrl K` |
| All shortcuts | `Ctrl /` or `?` |
| Switch panes | `Ctrl 1` `Ctrl 2` `Ctrl 3`, `F6` |
| Close / reopen tab | `Ctrl W` / `Ctrl Shift T` |
| Search all notes | `Ctrl Shift F` |
| Commit changes | `Ctrl Shift C` |

On macOS `Ctrl` means `Cmd`.

## Roadmap

See [docs/roadmap.md](docs/roadmap.md). Distribution plans: [docs/distribution.md](docs/distribution.md).

## Contributing

Issues and pull requests are welcome, see [docs/CONTRIBUTING.md](docs/CONTRIBUTING.md). Before a PR: `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. The [design system](https://claude.ai/artifact/CZdWdpncJh15k2ofdrqa5C) describes components and tokens.

## License

[Apache License 2.0](LICENSE). Contributions are licensed the same way.

### Credits

Bundled fonts, all under the SIL Open Font License 1.1 (texts in `assets/fonts` and in the app under Über Staged / Lizenzen):

- [Geist Sans, Geist Mono and Geist Pixel](https://github.com/vercel/geist-font) (Square, Grid, Circle, Triangle, Line): Copyright (c) 2023 Vercel, in collaboration with basement.studio
- [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono): Copyright (c) JetBrains s.r.o.

Icons: [Phosphor Icons](https://phosphoricons.com) (MIT).

## Bekannte Fehler

- **Notiz-Links `[[…]]` und „Verlinkt von“ unter Windows:** Der Klick auf einen Notiz-Link öffnet die Notiz noch nicht, und „Verlinkt von“ bleibt leer (der Tooltip löst den Link richtig auf). Unter Linux laufen die Tests; der Pfadvergleich ist vermutlich die Ursache, bisher unbestätigt. Wird als Nächstes untersucht.
