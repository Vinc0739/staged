# Plan for Staged 0.1.0

0.1.0 is the first public release. It ships when every milestone below is done and the
[release criteria](#release-criteria) hold. Short overview: [roadmap.md](roadmap.md).

Already in place: note tree, block editor (tables, formulas, code), links and backlinks,
split view with two panes, tabs, search, command palette, themes, PDF view, Git sync with
history, diff and branches, trash, debug mode.

Rules for every milestone: tests come with the change, `cargo fmt`, `cargo clippy` and
`cargo test` are green, and UI changes are tried in a real window.

## 1. Editor and blocks

- Inline formulas `$…$` in running text.
- Equation numbers for `equation` and `align` with `\label` and `\ref`.
- `\newtheorem`, theorem and proof environments as blocks.
- Visible error in the formula preview.
- Real tab characters in code follow the chosen tab width.
- Bracket matching ignores strings and comments.
- Table alignment per row and cell. Decide the storage format first; Markdown only knows columns.
- `Ctrl A` in a table cell selects the cell only.
- Block menu: change type, drag to move, duplicate.
- Configurable block toolbar (which buttons, which order).

## 2. Runnable Python and terminal blocks

Shared foundation, without any UI dependency:

- `src/exec/`: start a process, stream stdout and stderr separately, stop it, time limit,
  cap the output. `std::process` is enough.
- **Consent.** Notes arrive through Git and may come from someone else. Nothing runs on open,
  only on an explicit click or `Ctrl Enter`, after a confirmation. "Trust" is stored on the
  device only, per note **and content hash**, so changed code asks again.
- Output is shown under the block and is not written to the file unless the user turns that on.

Python block:

- Find interpreters (`.venv`, `PATH`, `py -0p`, Conda), skip the Windows Store alias, choose per
  note or as a default. Shared notes never contain interpreter paths.
- Run, stop, time limit, runtime and exit code.
- Diagnostics from `ruff server`, type errors, hover and completion from `basedpyright`
  (Pylance is licensed for Microsoft products only). Both are optional, installed by the user.
  One virtual file per note with non-Python lines blanked keeps line numbers identical.

Terminal block (```` ```terminal powershell ````):

- Start with a spike: ConPTY through `portable-pty`, emulation through `vt100`.
- Shell list as data: PowerShell and cmd first, later Git Bash, WSL, bash and zsh.
- Keyboard goes to the terminal while it has focus; `Esc` returns it to the editor.
- ANSI colours come from the theme.

## 3. Layout and navigation

- More than two panes, a tab bar per pane, tabs movable between panes.
- Save and restore the split layout; ask before closing a pane with unsaved text.
- Icons in all menus and context menus.

## 4. Documents and properties

- PDF: render pages while scrolling, select and copy text, search.
- Show PowerPoint (`.pptx`) files; today they can only be imported.
- Property types (text, number, date, choice) with filtering and sorting.
- Spell checking.
- Load themes from a `themes/` folder in the notes repository.

## 5. Sign-in and platforms

- GitHub sign-in with redirect back into the app (PKCE without a client secret, spike first).
- Register the GitHub app so that sign-in works without your own client ID.
- Windows, macOS and Linux builds tried by hand, CI running tests on pull requests.

## 6. English localization (last)

Done last, so that new texts from the milestones above are translated once.

- All UI strings come from one table per language; German and English. No new dependency
  unless the table proves too weak (plurals are the likely reason).
- Setting `appearance.language`: system (default), English, German.
- Command palette finds actions by search words in both languages.
- A test fails when a key is missing in one language.
- The roadmap shown inside the app follows the language.

## Release criteria

- All milestones done, no known data-loss or security bug.
- CI green on Windows, macOS and Linux; the app was used on each.
- README and screenshots match the release.
- Tag `v0.1.0`; `release.yml` builds the packages and `SHA256SUMS`. Builds are unsigned at first,
  and the release notes say so.

## After 0.1.0

GitLab sign-in, several repositories, merging branches, canvas, Vim motions, a persistent
Python session between blocks, package managers (winget, Scoop, Homebrew), signed builds.
