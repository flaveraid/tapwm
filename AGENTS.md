# Agent guide

tapwm is a touch-first scrolling Wayland compositor for Linux tablets built on Smithay. These rules keep the codebase small, fast, in spec, and easy to read.

```sh
cargo test -q -p tap-gesture --locked
cargo fmt --all --check && cargo clippy -q --workspace --all-targets --locked -- -D warnings && cargo test -q --workspace --locked
```

> **Warning:** Use debug builds while iterating. `[profile.release]` enables `lto = "fat"`, which links slowly.

## Workspace crates

| Crate | Path | Purpose |
|---|---|---|
| `tapwm` | `src/` | Wayland compositor |
| `tap-shell` | `tap-shell/` | Bar, Home, control panel, notifications |
| `tapboard` | `tapboard/` | On-screen keyboard |
| `tapdraw` | `tapdraw/` | Fonts, icons, app lists, config editing, `inotify` watch |
| `tapui` | `tapui/` | Settings, painting, keys, and clock for `tap-shell` |
| `tap-gesture` | `tap-gesture/` | Gesture schema, validation, and touch physics |

See [docs/development.md](docs/development.md) for layout, architecture invariants, and `unsafe` exceptions. See [docs/protocols.md](docs/protocols.md) for Wayland protocols.

## Engineering rules

- **Keep it small and decoupled:** Write compact, readable modules with high cohesion and low coupling. Follow the Unix philosophy: one type per job, explicit data flow.
- **Never poll:** Use event subscriptions (D-Bus signals, `inotify`, calloop, Wayland events, or blocking fd waits). Do not add busy loops or repeating idle timers.
- **Pick the lightweight option:** Optimize for speed, battery, and memory. Minimize wakeups, allocations, and dependencies; do not push back toward heavier designs.
- **Stay strictly in Wayland spec:** Implement Smithay and Wayland protocols as specified. If a requirement cannot be done in spec, say so plainly during planning instead of hacking around it.
- **Handle errors and unsafe explicitly:** Avoid `.unwrap()` in production code; return `Result` or `Option`. All crates set `unsafe_code = "deny"` — any `#[allow(unsafe_code)]` needs a `// SAFETY:` comment and an entry in [docs/development.md](docs/development.md#unsafe-code).
- **Keep `Cargo.lock` current:** Update it whenever dependencies change so `--locked` builds pass.
- **Sync docs with code:** Update `README.md` and `docs/` in the same change whenever behavior, config, or protocols change.

## Testing

For bug fixes, add a fast crate unit test or a few assertions to an existing feature test. Do not add standalone `Rig::new()` integration tests with hardcoded UI pixel coordinates or `thread::sleep` waits over 100 ms.

```sh
cargo test -q --test touch --locked
```

> **Warning:** Workspace tests run an in-memory compositor with real Wayland clients. They require `dbus-daemon` and `Xvfb`.

## Documentation rules

Write docs for a busy developer reading them for the first time.

- **Lead with why and how:** Start each doc with a 2-sentence summary, then a working, copy-pasteable example with real values (no `foo/bar` or `<value>`).
- **Plain English only:** Use active voice and everyday verbs. Never use *delve, leverage, seamless, robust, comprehensive, pivotal, empower, tapestry, orchestrate, utilize*.
- **Cut filler:** Do not explain what obvious code does. Explain *why* a choice or edge case exists.
- **Keep it scannable:** Max 3 lines per paragraph, bold lead-ins on bullets, happy path first, edge cases at the bottom.
- **Call out traps:** Mark gotchas, silent failures, and destructive actions with `> **Warning:**`.
