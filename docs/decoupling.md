# Decoupling

Steps to let each program run on its own. Ordered from lowest risk to largest; each step keeps
`cargo test --workspace --locked` passing.

`tap-profile`, `tap-progress`, and `tapboard` already work without private protocols. `tapwm`
also runs without `tap-shell`, `tap-lock`, or `tapboard`, and falls back when `tap-shell` exits.

## Steps

### 1. Give `tap-lock` its own config

`tapwm-lock-v1` is already optional (`tap-lock/src/wayland.rs`). The remaining tie to `tap-shell`
is defaulting `-c` to `~/.config/tap-shell/config.toml` (`tap-lock/src/main.rs`) and reading
clock format and colors through `tapui::config`.

- Default to `~/.config/tap-lock/config.toml` with built-in defaults.
- Optionally fall back to `tap-shell`'s config if explicitly desired.
- **Done when:** `tap-lock` runs on another `ext-session-lock` compositor without any `tap-shell` config file.

### 2. Move relative `assets/` includes into owning crates

These files reach outside their crate directory with `include_str!("../../assets/...")`:

- `tapui/src/keyboard/mod.rs` and `tapui/src/keyboard/languages.rs` (`keyboard.toml`, `layouts/`, `words/`)
- `tap-settings/src/files.rs` and `tap-settings/src/theme.rs` (`config.toml`, `matugen/*.toml`)
- Tests in `tapui/src/config.rs` and `tapboard/src/config.rs`

Move or embed them in the crates that own them.

- **Done when:** every crate builds and passes tests without referencing `../../assets/`.

### 3. Split `tapui` along consumer boundaries

`tapboard` only uses `tapui::keyboard` (layouts, words, defaults). `tap-lock` does not need
keyboard layouts or `zbus` power profiles.

- Move `tapui::keyboard` into its own crate, or gate `tapui` modules behind Cargo features.
- **Done when:** `tapboard` depends only on `tapdraw`, keyboard data, and `tap-profile`, and
  `tap-lock` does not pull in keyboard layouts or `zbus` profiles.

### 4. Generalize hardcoded `tap-shell` hooks in `tapwm`

- Replace hardcoded layer namespace checks (`tap-shell-new` in `src/layers.rs`,
  `tap-shell-panel` and `tap-shell-bubble` in `src/panels.rs`) with protocol requests or config flags.
- Replace sentinel strings `ON_BAR = "tap-shell"` (`src/wallpaper.rs`) and
  `LAUNCHER_ON_BAR = "bar"` (`src/bar.rs`) with checks against a connected bar client.
- Review `OWN` in `src/limits.rs` so third-party shells, lockers, and keyboards can receive the
  same features through `/etc/tapwm/programs.toml`.
- **Done when:** `src/` has no literal behavioral checks for `tap-shell`.

### 5. Isolate `tapwm-bar-v1` behind an internal backend in `tap-shell`

Outside `tap-shell/src/wayland/`, protocol types appear in:

- `tap-shell/src/view.rs` (outgoing requests)
- `tap-shell/src/map.rs`, `show_keys.rs`, `panel/plan.rs`, `draw/panel.rs` (`ShowKeys`)
- `tap-shell/src/wayland/pages.rs` (`PairPin`)

Move them behind shell-owned types, a backend interface, and capability flags (strip physics,
live previews, pair pins, shortcuts, panel pull gestures, `show_keys`, wallpaper handoff, lazy
X11). Keep `tapwm-bar-v1` as the first backend with no behavior change, and hide controls whose
capability is absent.

- **Done when:** `tapwm_bar_v1` is imported only inside `tap-shell/src/wayland/`.

### 6. Add a standard Wayland backend to `tap-shell`

- When `tapwm_bar_manager_v1` is absent (currently an error in `tap-shell/src/wayland/mod.rs`),
  fall back to `zwlr_foreign_toplevel_manager_v1` (list, activate, close) and optionally
  `ext_workspace_manager_v1`.
- Handle side-channels that `tapwm-bar-v1` carries: read `DISPLAY` directly (or make XEmbed tray
  opt-in) and draw the wallpaper on a `Layer::Background` surface when configured.
- Leave `tap-settings` as a suite configurator (`Part::missing` in `tap-settings/src/pages.rs`
  already handles absent programs), or split its config schemas later if needed.
- **Done when:** `tap-shell` runs (bar, windows, clock, notifications, tray, control panel) on
  another wlroots compositor such as Sway or Niri.
