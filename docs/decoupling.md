# Decoupling

Steps to let each program run on its own. Ordered from lowest risk to largest; each step kept
`cargo test --workspace --locked` passing. This is a historical record from before `tap-lock`,
`tap-profile`, `tap-progress`, `tap-settings`, program limits, and the standard `tap-shell` backend
were removed.

Steps 1–6 are done (`43f416d` through `c0ae58d`). `tap-profile`, `tap-progress`, and `tapboard`
work without private protocols; `tap-lock` uses its own config with optional `tapwm-lock-v1`;
`tap-shell` falls back to standard Wayland protocols when `tapwm-bar-v1` is absent; and `tapwm`
runs without `tap-shell`, `tap-lock`, or `tapboard`, falling back when `tap-shell` exits.

## Completed steps

### 1. Give `tap-lock` its own config (`43f416d`)

- `tap-lock` defaults `-c` to `~/.config/tap-lock/config.toml` with built-in defaults
  (`tap-lock/assets/lock.toml`, `tap-lock/src/config.rs`).
- `tapwm-lock-v1` remains optional (`tap-lock/src/wayland.rs`), so `tap-lock` runs on another
  `ext-session-lock` compositor without any `tap-shell` config file.

### 2. Move relative `assets/` includes into owning crates (`63b5b38`)

- Moved crate assets out of `../../assets/` into `tap-settings/assets/`, `tapboard/assets/`, and
  `tapui/assets/` (keyboard assets later moved to `tap-keyboard/assets/` in step 3).
- Only the root integration test `tests/touch/shell.rs` still reads `../../assets/config.toml`,
  `../../assets/matugen/tapwm.toml`, and `../../tapboard/assets/matugen/tapboard.toml` to compare
  them against `tap-settings/assets/`.

### 3. Split `tapui` along consumer boundaries (`ed8d272`)

- Extracted keyboard defaults, layouts, and word lists into `tap-keyboard`.
- Gated `tapui`'s `profiles` and `portal` modules behind Cargo features so `tap-lock` leaves out
  `zbus` and keyboard layouts, and `tapboard` depends on `tap-keyboard`, `tap-profile`, and
  `tapdraw` rather than `tapui`.

### 4. Generalize hardcoded `tap-shell` hooks in `tapwm` (`25434a9`)

- Added `set_surface_role` (`empty_page`, `self_animated`) to `protocols/tapwm-bar-v1.xml` instead
  of matching layer namespaces (`tap-shell-new`, `tap-shell-panel`, `tap-shell-bubble`) in
  `src/layers.rs` and `src/panels.rs`.
- Replaced `ON_BAR = "tap-shell"` (`src/wallpaper.rs`) and `LAUNCHER_ON_BAR = "bar"` (`src/bar.rs`)
  with `ON_BAR = "bar"` in `src/bar.rs`, checked against a connected bar client.
- Replaced `OWN` in `src/limits.rs` with `only_from_tapwm` in `/etc/tapwm/programs.toml` (keeping
  `tap-shell` in `ALWAYS` alongside `swaylock`, `tap-lock`, and `tapboard`).

### 5. Isolate `tapwm-bar-v1` behind an internal backend in `tap-shell` (`908b66d`)

- Added `tap-shell/src/backend.rs` with shell-owned types and capability flags, and moved the
  `tapwm-bar-v1` implementation into `tap-shell/src/wayland/tapwm.rs`.
- `tapwm_bar_v1` is imported only inside `tap-shell/src/wayland/`.

### 6. Add a standard Wayland backend to `tap-shell` (`c0ae58d`)

- Added `tap-shell/src/wayland/standard.rs` when `tapwm_bar_manager_v1` is absent, using
  `zwlr_foreign_toplevel_manager_v1` (list, activate, close) with an `ext_workspace_manager_v1`
  fallback and optional `zxdg_output_manager_v1`.
- Side-channels read `DISPLAY` directly and draw the configured `wallpaper` on a background layer
  surface when `wallpaper_handoff` is false (`tap-shell/src/wayland/mod.rs`,
  `tapui/assets/shell.toml`).
- `tap-settings` remains a suite configurator (`Part::missing` in `tap-settings/src/pages.rs`
  already handles absent programs).
