# Development

This doc holds the repo invariants that you cannot guess from the file tree: screen ownership, rendering boundaries, `unsafe` exceptions, and protocols. Read [AGENTS.md](../AGENTS.md) first for coding and documentation rules.

```sh
cargo test -q --workspace --locked
```

## Layout

| Path | Contents |
|---|---|
| `src/` | `tapwm` compositor |
| `tap-shell/` | Bar, Home, control panel, notifications |
| `tapboard/` | On-screen keyboard |
| `tapdraw/` | Shared fonts, icons, app lists, config editing, `inotify` watching |
| `tapui/` | Settings, painting, keys, and clock for `tap-shell` |
| `tap-gesture/` | Shared gesture schema, validation, and touch physics |
| `protocols/` | Wayland XML protocols missing from Smithay |
| `assets/` | Default settings, matugen templates, wallpaper, desktop files |
| `packaging/` | [Fedora package](packaging.md) |

## Architecture invariants

- **Multiple screens:** `App::monitors` owns all screens and tracks which is active, which is the tablet, and which holds the pointer. There is no global "current screen" — ask with `monitors.tablet()` or `monitors.holding(&window)`.
  Methods touching one screen live on `Monitor` (takes `&Monitor` to read, `MonitorId` to mutate so gone screens are safe no-ops). Only the pointer uses cross-screen coordinates.
- **One type per job:** Group state by responsibility (`Input`, `Settings`, `Lock`). Put single-job logic on that type; put cross-type wiring on `App`.
- **Read-only rendering:** `App::scene` builds a snapshot `Scene` for one screen. Drawing and recording read only `Scene`, never `App`. Backends return `Drawn`; `frames.rs` schedules the next frame.
- **At rest:** No repeating timers. Watch settings files with `inotify`, and only send frame callbacks to off-screen windows after one of them draws.
- **Shell boundary:** `tapwm` owns window and Home movement plus previews; `tap-shell` draws the bar and drives layout over `tapwm-bar-v1`. If `tap-shell` crashes, `tapwm` restores windows.

## Feature flags

Keep consumers lean by leaving optional modules behind Cargo features:

- **`tapui`:** `buffers`, `clock`, `keys`
- **`tapdraw`:** `portal`, `wayland`
- **`tap-gesture`:** `serde` (off by default so `tap-shell` pulls zero required deps)

## Tests

```sh
cargo fmt --all --check
cargo clippy -q --workspace --all-targets --locked -- -D warnings
cargo test -q --workspace --locked
```

> **Warning:** Full workspace tests need `dbus-daemon` and `Xvfb`, but no physical display.

## Unsafe code

`unsafe_code = "deny"` across the workspace. Every `#[allow(unsafe_code)]` exception must explain why it is sound in a `// SAFETY:` comment and appear here:

- `src/state.rs`, `src/backend/tty/mod.rs`: calls required by Smithay and calloop
- `src/capture/mod.rs`: copies screenshots into shared memory
- `src/window_icon.rs`: copies window icons out of shared memory

## Protocols

| Purpose | Protocol |
|---|---|
| Panels, launchers, wallpaper, keyboards | `wlr-layer-shell` |
| On-screen typing | `virtual-keyboard` |
| Touchpad gestures in apps | `pointer-gestures` v3 |
| Input methods | `input-method` v2, `text-input` v3 |
| Window lists | `wlr-foreign-toplevel-management`, `ext-foreign-toplevel-list` |
| Activation | `xdg-activation` |
| Dialogs | `xdg-dialog`, `xdg-foreign` v1 and v2 |
| Window icons | `xdg-toplevel-icon` |
| Lock screen | `ext-session-lock` |
| Idle | `ext-idle-notify`, `idle-inhibit` |
| Screen off | `wlr-output-power-management` |
| Output configuration | `wlr-output-management` |
| Night light | `wlr-gamma-control` |
| Output info | `xdg-output` |
| Screenshots and recording | `wlr-screencopy`, `ext-image-copy-capture` |
| Clipboard and primary selection | `wlr-data-control`, `ext-data-control`, `primary-selection` |
| Exact frame times for video players | `presentation-time` v2 |
| Explicit GPU sync (real screens only) | `linux-drm-syncobj` |
| Rendering, scaling, cursor, decorations | `linux-dmabuf`, `viewporter`, `fractional-scale`, `cursor-shape`, `xdg-decoration` |
| Sandboxed apps | `security-context` |
| `tap-shell` | `tapwm-bar` v1 (private; may change between versions) |
