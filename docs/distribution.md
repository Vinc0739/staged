# Distribution concept

Status: concept. Items marked **[Vinc]** need a decision, an account or money.

## Channels

| Channel | Platform | Status | Notes |
| --- | --- | --- | --- |
| GitHub Releases | all | `release.yml` (draft release, unsigned) | Source of truth; every other channel points at these files. SHA256SUMS included. |
| winget | Windows | planned | PR to `microsoft/winget-pkgs` with the installer URL + hash (`wingetcreate` or `winget-releaser` action). Works unsigned but SmartScreen warns. |
| Scoop | Windows | planned | Own bucket (`Vinc0739/scoop-staged`) pointing at the zip; autoupdate block in the manifest. Cheap, no review. |
| Homebrew cask | macOS | planned | Own tap `Vinc0739/homebrew-tap` first; official `homebrew-cask` requires notarised apps and some notability. |
| AppImage | Linux | `release.yml` | Built on Ubuntu 22.04 for glibc compatibility. Vulkan/GL come from the host. |
| Flatpak (Flathub) | Linux | later | Needs a manifest and review; sandbox must allow the notes folder and `git` (host-spawn or bundled git). Decide after the AppImage feedback. |
| AUR / .deb / .rpm | Linux | community | Not planned officially. |

## Signing

| Platform | Without | With | Cost |
| --- | --- | --- | --- |
| Windows | SmartScreen "unknown publisher" warning that fades with reputation | Authenticode. Options: Azure Trusted Signing (about 10 USD/month, individual eligibility limited by region), OV certificate (about 100-250 USD/year, cloud HSM required since 2023), EV (about 250-400 USD/year, instant reputation) | **[Vinc]** choose option |
| macOS | Gatekeeper blocks; users must right-click > Open (or `xattr -d com.apple.quarantine`) | Apple Developer Program (99 USD/year): Developer ID certificate, hardened runtime, `notarytool`, staple | **[Vinc]** enrol |
| Linux | nothing needed | optional GPG signature of SHA256SUMS | free |

`release.yml` already signs conditionally. Secrets to add once accounts exist: `WINDOWS_CERT_PFX_BASE64`, `WINDOWS_CERT_PASSWORD`, `APPLE_CERT_P12_BASE64`, `APPLE_CERT_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_PASSWORD`. TODO: notarisation is wired but untested; Azure Trusted Signing needs a different step than the PFX one.

## Auto-update

Phase 1 (v0.x): none. The app may check `https://api.github.com/repos/Vinc0739/staged/releases/latest` once per day (setting, default on) and show a non-modal hint with a link. No download, no install in the app.
Phase 2: in-app update with signature verification (needs signing first; candidates: `self_update` crate, or Velopack). Package managers (winget, Scoop, brew) handle updates for their users. **[Vinc]** decide whether the update check is acceptable (it is the only network call besides Git).

## Versioning and changelog

- SemVer. `0.x` while pre-release; breaking settings/file-format changes bump the minor.
- Tag `vX.Y.Z` triggers the release; the version in `Cargo.toml` must match (add a CI check later).
- Release notes: GitHub generated notes from PR titles, edited by hand before publishing the draft. Conventional commit prefixes (`feat:`, `fix:`) keep them readable. Optional `CHANGELOG.md` later (Keep a Changelog).
- Pre-release tags (`v0.2.0-rc.1`) become GitHub pre-releases automatically.

## First-run onboarding

1. **Willkommen**: one screen, the slogan, "Los geht's".
2. **Notizordner**: pick or create (default `~/Notizen`, see `files.root`); existing Markdown folders are adopted as they are; nothing is written until the first note.
3. **GitHub (optional)**: "Mit GitHub verbinden" or "Später"; the app is fully usable locally. Explains in two sentences what is synced and that the token stays in the system keychain.
4. **Tastenkürzel-Tour**: three to five steps (Befehlspalette `Strg K`, neue Notiz, Tabs, Änderungen committen), skippable, reachable again from the Help menu.
5. **Beispielnotiz**: a "Willkommen bei Staged" note with a table, formula and checklist, created in the chosen folder (opt-out checkbox on step 2).

## Privacy

No telemetry, no analytics, no accounts of ours. Network traffic: Git operations with the user's own provider, the OAuth device flow, and (if enabled) the daily update check. Notes never leave the machine except through the user's own Git remote. Tokens are stored only in the OS keychain. State this in the README, the onboarding and a `PRIVACY.md` before 1.0.

## Crash handling

- Rust panics: hook writes a report (version, OS, backtrace, no note content) to `<config>/crashes/`; the next start offers "Bericht öffnen / in Issue kopieren". Nothing is uploaded automatically.
- Unsaved text is protected by the existing close-tab backup; add periodic recovery snapshots for open buffers.
- Release builds should keep `panic = "unwind"` so the hook runs; Windows release builds should set the GUI subsystem (`windows_subsystem = "windows"`) so no console opens. **[Vinc]** confirm with the src owner: currently not set in `src/main.rs`.
