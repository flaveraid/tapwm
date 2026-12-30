# Development

## Layout

| Path | Contents |
|---|---|
| `src/` | tapwm, the compositor |
| `tap-shell/` | Bar, Home, control panel, notifications, tray |
| `tapboard/` | On-screen keyboard |
| `tapdraw/` | Shared code: fonts, icons, installed apps, editing and watching settings files |
| `tapui/` | Shared code: settings of tap-shell, painting, keys, clock |
| `tap-gesture/` | Shared gesture schema, validation, and touch physics primitives |
| `tap-keyboard/` | Default keyboard settings, layouts, and word lists of tapboard |
| `protocols/` | Protocols that Smithay does not have |
| `assets/` | Default settings, matugen templates, wallpaper, desktop files |
| `packaging/` | [Fedora package](packaging.md) |
| `tools/` | `word-lists.py` |

### tapwm

| File in `src/` | Purpose |
|---|---|
| `state.rs` | Compositor state and main loop |
| `handlers.rs` | Wayland protocols |
| `input/` | Touch, pointer and keyboard routing, grabs (`grabs.rs`), gestures and shortcuts (`dispatch.rs`) |
| `gesture.rs` | Gesture recognition; decides which touches apps get |
| `render.rs` | What to draw |
| `backend/` | Screen, desktop window, and in-memory for tests |
| `config.rs`, `colors.rs` | Settings file, `colors.toml` |
| `problems.rs` | Shows mistakes in the settings on the screen |
| `strip.rs` | Window positions and scrolling |
| `floating.rs`, `foreign.rs` | Floating windows; dialogs of other programs |
| `overview.rs`, `overview_buttons.rs`, `labels.rs` | Overview, its buttons, and its icons and names |
| `activation.rs` | Which programs may bring a window to the front |
| `monitors.rs` | Several screens |
| `rotation.rs`, `screen.rs` | Rotation; screen off and night light |
| `wallpaper.rs` | Has the `wallpaper-program` show the wallpaper |
| `animation.rs`, `panels.rs`, `closing.rs` | Animation settings; panels; closed windows |
| `layers.rs`, `toplevels.rs`, `workspaces.rs` | Panels, window list and workspaces for shells |
| `bar.rs` | Moves windows for tap-shell and draws previews |
| `shortcuts.rs`, `shortcut_label.rs` | Shortcuts sent by gestures and the bar, and their label |
| `keyboards.rs`, `text_input.rs` | Keyboard detaching; when the on-screen keyboard shows |
| `virtual_keyboard.rs`, `input_method.rs`, `typing_help.rs` | On-screen typing, input methods, text for word suggestions |
| `lock.rs`, `lock_surface.rs` | Lock screen |
| `watcher.rs` | Ends the login if tapwm dies while locked |
| `sleep.rs`, `idle.rs`, `power_button.rs` | Sleep and cover, idle, power button |
| `sandbox.rs`, `start.rs` | App permissions, launching commands |
| `capture/`, `touches.rs` | Screenshots and recording (`wlr.rs`, `ext.rs`); show touches |
| `session.rs`, `x11.rs` | D-Bus and systemd session; X11 apps |

**Several screens:** `App::monitor` holds the current screen; the others wait in `App::parked`. `App::on(monitor, ...)` swaps
them to work on another screen. Coordinates start at the corner of each screen. Only the pointer has one position
across all screens.

**At rest:** no repeating timers. Settings files are watched, and frames for windows off screen are only sent after
one of them has drawn.

### tap-shell

tapwm moves the windows and Home, and draws the previews. tap-shell draws the bar and tells tapwm where the strip should
be, over the `tapwm-bar-v1` protocol. If tap-shell crashes, tapwm restores the windows.

Each picture is a list of shapes, text and icons. Only rows that differ from the last picture are painted.

| File in `tap-shell/src/` | Purpose |
|---|---|
| `view.rs` | Combines everything for one screen |
| `backend.rs` | Backend interface, types, and capability flags |
| `wayland/`, `protocol.rs` | Connection to tapwm (`wayland/tapwm.rs` for `tapwm-bar-v1`) |
| `map.rs`, `pills.rs` | Positions of bar items and shortcuts |
| `touch.rs` | Touch |
| `draw/` | Painting |
| `card.rs`, `popup.rs`, `sheet.rs` | Temporary surfaces, and window menus |
| `home/` | Home: search bar, pinned apps, and all-apps grid |
| `page.rs`, `finder.rs`, `launch.rs` | Home and search surfaces, search, starting apps |
| `panel/` | Control panel and power menu |
| `system.rs` | Brightness, volume, power profiles, power off |
| `show_keys.rs` | Auto keyboard |
| `notices/`, `bubble.rs` | Notifications |
| `tray/`, `bus.rs` | Tray icons, menus and pins; shared D-Bus code |

### tapboard

| File in `tapboard/src/` | Purpose |
|---|---|
| `wayland.rs` | Connection to the compositor, touches and virtual keyboard |
| `board.rs`, `field.rs` | Key presses and releases; text field state |
| `layout.rs`, `characters.rs`, `menu.rs` | Key layouts, characters and held-key menus |
| `draw.rs`, `picture.rs` | Painting the keyboard, pixels and shapes |
| `config.rs`, `theme.rs` | Settings; dark or light from the settings portal |

### tapui

Programs use this instead of each other. tapdraw is below it.

| File in `tapui/src/` | Purpose |
|---|---|
| `config.rs` | Settings of tap-shell |
| `canvas.rs`, `labels.rs`, `buffers.rs` | Painting, text, picture memory |
| `keys.rs`, `motion.rs`, `rect.rs`, `text.rs` | Keyboard, springs, places, search text |
| `clock.rs`, `profiles.rs` | Time and battery, power profiles |
| `portal.rs` | Folder picker and desktop color scheme through the portal |

`buffers`, `clock`, `keys`, `profiles`, and `portal` are behind Cargo features so consumers only pull in what they use.

### tap-gesture

| File in `tap-gesture/src/` | Purpose |
|---|---|
| `schema.rs` | Shared directions, edges, pinches, triggers, places, action metadata, and validation |
| `physics.rs` | Shared touch constants, velocity trackers, `DragGate`, `Momentum`, and `Spring` |

`serde` is behind a Cargo feature so `tap-gesture` has zero required dependencies for `tap-shell`.

### tap-keyboard

| File in `tap-keyboard/src/` | Purpose |
|---|---|
| `lib.rs` | Default keyboard settings and user layout folder name |
| `languages.rs`, `words.rs` | Languages, layouts, and word suggestions of tapboard |

### tapdraw

| File in `tapdraw/src/` | Purpose |
|---|---|
| `lib.rs` | Painting icons and text (`Painter`) |
| `icons.rs`, `apps.rs` | App icons and names; installed apps |
| `fonts.rs` | Finding and sharing fonts |
| `keys.rs` | Keyboard shortcuts as text |
| `settings.rs` | Changing single lines in settings files |
| `watch.rs` | Notices changed files (inotify) |
| `folders.rs` | User directories |
| `picture.rs` | Reading and cropping pictures |
| `wayland.rs` | Wayland queue polling and SHM buffers (behind `wayland` feature) |

## Tests

```sh
cargo test --workspace --locked
```

Runs the compositor in memory with real Wayland clients, simulated fingers and monitors. Requires `dbus-daemon` and
`Xvfb`, but no screen. CI also runs `cargo fmt --all --check` and
`cargo clippy --workspace --all-targets --locked -- -D warnings`.

## Unsafe code

Denied by default. Each of the three `#[allow(unsafe_code)]` exceptions states why it is sound:

- `src/state.rs`, `src/backend/tty.rs`: calls that Smithay and calloop require
- `src/capture/mod.rs`: copies screenshots into shared memory

## Protocols

| Purpose | Protocol |
|---|---|
| Panels, launchers, wallpaper, on-screen keyboards | wlr-layer-shell |
| On-screen typing | virtual-keyboard |
| Input methods | input-method v2, text-input v3 |
| Window lists | wlr-foreign-toplevel-management, ext-foreign-toplevel-list |
| Workspaces | ext-workspace |
| Bringing a window to the front | xdg-activation |
| Dialogs | xdg-dialog, xdg-foreign v1 and v2 |
| Lock screen | ext-session-lock |
| Idle | ext-idle-notify, idle-inhibit |
| Screen off | wlr-output-power-management |
| Night light | wlr-gamma-control |
| Output info | xdg-output |
| Screenshots and recording | wlr-screencopy, ext-image-copy-capture |
| Clipboard history and primary selection | wlr-data-control, ext-data-control, primary-selection |
| Rendering, scaling, cursor, decorations | linux-dmabuf, viewporter, fractional-scale, cursor-shape, xdg-decoration |
| Sandboxed apps | security-context |
| tap-shell | tapwm-bar v1 (private, changes between versions) |
