# CI

Workflows: `.github/workflows/ci.yml` (build, test, deny, audit), `sccache-prune.yml` (nightly cache cleanup), `release.yml`.

## sccache on Cloudflare R2

Compiled crates are cached in the private R2 bucket `staged-sccache` (`ci/<os-key>/` prefix, one per OS and CPU).
`main` writes the cache, pull requests only read it. Runs without the secrets (fork PRs, Dependabot) build uncached and stay green.

### Setup (once, by hand)

1. R2 bucket `staged-sccache`, private. Lifecycle rule: delete objects after 14 days.
2. Two R2 API tokens, each limited to this bucket: *Object Read only* and *Object Read & Write*.
3. GitHub, Settings, Secrets and variables, Actions:
   - Secrets: `R2_READ_KEY_ID`, `R2_READ_SECRET`, `R2_WRITE_KEY_ID`, `R2_WRITE_SECRET`
   - Variables: `R2_ACCOUNT_ID`, `R2_BUCKET` (`staged-sccache`)
   - Do not add R2 secrets to the Dependabot secret store.

Rotation: create new tokens, replace the four secrets, delete the old tokens.

### Size limit (5 GB)

sccache cannot cap S3 storage and R2 lifecycle rules only delete by age. `sccache-prune.yml` runs nightly and deletes the oldest
objects until at most 4.5 GB remain; it fails if more than 5 GB are still in use. Dry run: *Actions, sccache-prune, Run workflow* (dry-run is the default).

### Poisoned cache

Run the CI workflow manually (*Run workflow*) with `recache` ticked, on `main`. sccache then ignores existing entries and overwrites them.

## Self-hosted runner (`coolify-runner`, Raspberry Pi 4B, 4 GB, arm64)

The runner takes only the light jobs: `fmt`, `cargo-deny`, `cargo-audit`. Repository variable `LIGHT_RUNNER` selects it:

- Value `["self-hosted","linux","arm64","coolify-runner"]` (labels as registered), unset = GitHub `ubuntu-latest`.
- Runner offline: delete or empty the variable, the jobs run on GitHub again.

Compiling GPUI needs several GB of RAM per rustc and a cold arm64 cache would take hours, so `test` (clippy and tests) stays on GitHub runners.
The arm64 runner needs `rustup`, `git`, `curl`, `gcc`, `pkg-config`, `libssl-dev` (for `cargo-deny`/`cargo-audit` installs, `taiki-e/install-action` downloads prebuilt binaries).
Security: register the runner for this repository only, require approval for outside collaborators, run it without root.

## Targets (measure after the first warm runs)

Linux test job warm under 6 min, Windows under 10 min. Record before/after numbers here.
