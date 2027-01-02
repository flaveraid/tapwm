# Development

This doc holds the repo invariants that you cannot guess from the file tree: screen ownership, rendering boundaries, and `unsafe` exceptions. Read [AGENTS.md](../AGENTS.md) first for coding and documentation rules.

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
- **`tap-shell`:** `gpu` (on by default; set `TAP_SHELL_BACKEND=shm` to force `wl_shm`)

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
- `src/capture/record.rs`: copies screenshots into shared memory
- `src/window_icon.rs`: copies window icons out of shared memory
- `tap-shell/src/gpu/dmabuf.rs`: maps the read-only `zwp_linux_dmabuf_feedback_v1` format table with `mmap(PROT_READ, MAP_PRIVATE)`
- `tap-shell/src/gpu/gl_api.rs`: loads EGL/GLES2 symbols via `libloading` and compiles/links GLSL programs
- `tap-shell/src/gpu/egl.rs`: invokes EGL/GLES2 C functions for context lifecycle, DMA-BUF FBO targets, state changes, and batched drawing
- `tap-shell/src/gpu/texture.rs`: invokes GLES2 texture upload, binding, filter, and deletion calls

## Protocols

[Wayland protocols](protocols.md) lists what `tapwm` offers and what is on the roadmap. Update it whenever you add, remove, or raise the version of a protocol.
