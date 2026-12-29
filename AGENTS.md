# Agent guide

tapwm is a touch-first scrolling Wayland compositor for Linux tablets. For crate
layouts and architecture details, see [docs/development.md](docs/development.md).

## Workspace crates

| Crate | Path | Purpose |
|---|---|---|
| `tapwm` | `src/` | Wayland compositor |
| `tap-shell` | `tap-shell/` | Bar, Home, control panel, notifications, tray |
| `tap-settings` | `tap-settings/` | Touch settings app |
| `tapboard` | `tapboard/` | On-screen keyboard |
| `tap-lock` | `tap-lock/` | Lock screen |
| `tapdraw` | `tapdraw/` | Shared fonts, icons, shortcuts, config file editing |
| `tapui` | `tapui/` | Shared settings, painting, keys, clock |
| `tap-gesture` | `tap-gesture/` | Shared gesture schema, validation, and touch physics |
| `tap-keyboard` | `tap-keyboard/` | Default keyboard settings, layouts, and word lists |
| `tap-progress` | `tap-progress/` | Reports terminal progress (OSC 9;4) to tap-shell |
| `tap-profile` | `tap-profile/` | Span and GPU timing profiler |

## Verification workflow

Use `-q` on `cargo` commands to keep output concise.

1. Run targeted tests while iterating:
   ```sh
   cargo test -q -p <crate> --locked
   cargo test -q --test touch -- <filter> --locked
   ```
   Debug `cargo build` avoids the slow `lto = "fat"` link in `[profile.release]`.
2. Run the full CI checks before finishing:
   ```sh
   cargo fmt --all --check
   cargo clippy -q --workspace --all-targets --locked -- -D warnings
   cargo test -q --workspace --locked
   ```

## Conventions

- **Unsafe code:** `unsafe_code = "deny"` in all crates. Any `#[allow(unsafe_code)]`
  exception must include a `// SAFETY:` comment and be listed in
  [docs/development.md](docs/development.md#unsafe-code).
- **Error handling:** avoid `.unwrap()` in production code; return `Result`/`Option`
  or handle errors explicitly.
- **Dependencies:** keep `Cargo.lock` up to date so `--locked` builds pass.
- **Docs and comments:** write in terse, plain English matching the existing docs.

## Testing rule

For bug fixes, add a fast crate unit test or a few assertions to an existing
feature test. Do not append standalone `Rig::new()` integration tests with
hardcoded UI pixel coordinates or `thread::sleep` waits longer than 100 ms.
