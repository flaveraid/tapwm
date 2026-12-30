# Development

## Layout

| Path | Contents |
|---|---|
| `src/` | tapwm, the compositor |
| `tap-shell/` | Bar, Home, control panel, notifications, tray |
| `tapboard/` | On-screen keyboard |
| `tap-lock/` | Lock screen of tap-shell |
| `tap-settings/` | Settings app |
| `tap-progress/` | Reports the progress of terminal programs to tap-shell |
| `tap-profile/` | [Profiler](#profiling), and the code for it in all programs |
| `tapdraw/` | Shared code: fonts, icons, installed apps, editing and watching settings files |
| `tapui/` | Shared code: settings of tap-shell, painting, keys, clock |
| `tap-gesture/` | Shared gesture schema, validation, and touch physics primitives |
| `tap-keyboard/` | Default keyboard settings, layouts, and word lists of tapboard |
| `protocols/` | Protocols that Smithay does not have |
| `assets/` | Default settings, matugen templates, wallpaper, desktop files |
| `packaging/` | [Fedora package](packaging.md) |
| `tools/` | `measure.py`, `word-lists.py` |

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
| `pip.rs`, `pip_shell.rs` | Picture-in-picture, and its protocol |
| `overview.rs`, `overview_buttons.rs`, `labels.rs` | Overview, its buttons, and its icons and names |
| `activation.rs` | Which programs may bring a window to the front |
| `monitors.rs`, `output_settings.rs` | Several screens, display settings |
| `rotation.rs`, `screen.rs` | Rotation; screen off and night light |
| `wallpaper.rs`, `drift.rs` | Has the `wallpaper-program` show the wallpaper; moves it |
| `blur.rs`, `blur_shell.rs` | Background blur, and its protocol |
| `animation.rs`, `panels.rs`, `closing.rs` | Animation settings; panels; closed windows |
| `layers.rs`, `toplevels.rs`, `workspaces.rs` | Panels, window list and workspaces for shells |
| `bar.rs` | Moves windows for tap-shell and draws previews |
| `shortcuts.rs`, `shortcut_label.rs` | Shortcuts sent by gestures and the bar, and their label |
| `keyboards.rs`, `text_input.rs` | Keyboard detaching; when the on-screen keyboard shows |
| `virtual_keyboard.rs`, `input_method.rs`, `typing_help.rs` | On-screen typing, input methods, text for word suggestions |
| `lock.rs`, `lock_keys.rs`, `lock_surface.rs` | Lock screen |
| `watcher.rs` | Ends the login if tapwm dies while locked |
| `sleep.rs`, `idle.rs`, `power_button.rs` | Sleep and cover, idle, power button |
| `sandbox.rs`, `limits.rs`, `start.rs` | App permissions, program limits, launching commands |
| `capture/`, `touches.rs` | Screenshots and recording (`wlr.rs`, `ext.rs`); show touches |
| `session.rs`, `x11.rs` | D-Bus and systemd session; X11 apps |
| `memory.rs` | Returns memory to the system |
| `timing.rs` | Times of the graphics chip for `tap-profile` |

**Several screens:** `App::monitor` holds the current screen; the others wait in `App::parked`. `App::on(monitor, ...)` swaps
them to work on another screen. Coordinates start at the corner of each screen. Only the pointer has one position
across all screens.

**At rest:** no repeating timers. Settings files are watched, and frames for windows off screen are only sent after
one of them has drawn.

**Blur:** the area behind is drawn at half size, halved in steps and enlarged again. Texture filtering does the
mixing, without shaders. The result is cached until something behind it changes.

### tap-shell

tapwm moves the windows and Home, and draws the previews. tap-shell draws the bar and tells tapwm where the strip should
be, over the `tapwm-bar` protocol. If tap-shell crashes, tapwm restores the windows.

Each picture is a list of shapes, text and icons. Only rows that differ from the last picture are painted. Lists are cut
into bands on surfaces of their own, which tapwm moves when the list scrolls.

| File in `tap-shell/src/` | Purpose |
|---|---|
| `view.rs` | Combines everything for one screen |
| `backend.rs` | Backend interface, types, and capability flags |
| `wayland/`, `protocol.rs` | Connection to the compositor (`wayland/tapwm.rs` for `tapwm-bar-v1`, `wayland/standard.rs` for `wlr-foreign-toplevel-management` / `ext-workspace`) |
| `map.rs`, `pills.rs` | Positions of bar items and shortcuts |
| `touch.rs` | Touch |
| `draw/`, `glass.rs`, `bands.rs` | Painting, see-through areas, scrolling lists |
| `card.rs`, `popup.rs`, `sheet.rs` | Temporary surfaces, and window menus |
| `home/` | Home: widgets, layout, pins, groups, categories, fan |
| `page.rs`, `finder.rs`, `launch.rs` | Home and search surfaces, search, starting apps |
| `panel/` | Control panel and its pages |
| `system.rs`, `system/` | Brightness, volume, monitors, power off |
| `radios/`, `airplane.rs` | Wi-Fi, Bluetooth, mobile data, airplane mode |
| `show_keys.rs` | Auto keyboard |
| `notices/`, `bubble.rs` | Notifications |
| `tray/`, `bus.rs` | Tray icons, menus and pins (`old.rs`: X11); shared D-Bus code |
| `progress.rs` | Progress of apps |
| `wallpaper.rs`, `weather.rs` | Wallpaper; Home weather widget |

### tap-settings

Add new settings to `pages.rs`, with a literal title and a short note. A test checks that tapwm, tap-shell and tapboard
accept everything the app writes.

| File in `tap-settings/src/` | Purpose |
|---|---|
| `pages.rs`, `search.rs` | Pages, settings and search |
| `files.rs` | Edits the settings files |
| `gestures.rs`, `regions.rs`, `shortcuts.rs`, `bindings.rs` | Gestures, regions, shortcuts, `[[key]]` bindings |
| `pictures.rs`, `theme.rs` | Wallpapers; colors with matugen |
| `view/`, `draw.rs`, `wayland.rs` | Layout, scroll, sheets and input, painting, window |

### tap-lock

| File in `tap-lock/src/` | Purpose |
|---|---|
| `config.rs` | Settings file and `colors.toml` |
| `gate.rs`, `view.rs`, `draw.rs` | Input; layout and painting of one screen |
| `wayland.rs`, `protocol.rs` | Connection to the compositor |
| `secret.rs` | Keeps the typed password |
| `checker.rs`, `pam.rs` | Process that checks passwords with PAM |

### tap-progress

| File in `tap-progress/src/` | Purpose |
|---|---|
| `terminal.rs` | Connects the program and the terminal |
| `scan.rs`, `report.rs` | Finds progress reports and sends them |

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
| `canvas.rs`, `labels.rs`, `glass.rs`, `buffers.rs` | Painting, text, picture memory |
| `keys.rs`, `motion.rs`, `rect.rs`, `text.rs` | Keyboard, springs, places, search text |
| `clock.rs`, `profiles.rs`, `memory.rs` | Time and battery, power profiles, returning memory |
| `portal.rs` | Folder picker and desktop color scheme through the portal |

`buffers`, `clock`, `keys`, `profiles`, and `portal` are behind Cargo features so consumers only pull in what they use (for
example, `tap-lock` leaves out `zbus` and `tap-settings` leaves out `jiff` and `tapui::buffers`).

### tap-gesture

| File in `tap-gesture/src/` | Purpose |
|---|---|
| `schema.rs` | Shared directions, edges, pinches, triggers, places, action metadata, and validation |
| `physics.rs` | Shared touch constants, velocity trackers, `DragGate`, `Momentum`, and `Spring` |

`serde` is behind a Cargo feature so `tap-gesture` has zero required dependencies for `tap-shell`, `tap-settings`, and
`tap-lock`.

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

## Profiling

Use: [Profiling](profiling.md). While nobody records, a step costs one check of a flag.

```rust
let _span = tap_profile::span("name of the step");
```

- The main loop of each program holds a `tap_profile::pass()` until it waits.
- `renderer.timed("name", |renderer| ...)` in tapwm also measures the graphics chip.
- Names are fixed text, never data of the user.

`tap-profile` makes `$XDG_RUNTIME_DIR/tap-profile/until` with the time at which to stop. Running programs look for it
when they wake up, at most four times per second, and write their steps next to it.

| File | Purpose |
|---|---|
| `tap-profile/src/lib.rs` | Used by all programs to write down their steps |
| `tap-profile/src/main.rs` | Recorder |
| `tap-profile/src/system.rs` | Numbers from the kernel |
| `tap-profile/src/report.rs` | Report, timeline, comparison |

Functions instead of steps: `perf record -g -p $(pidof -s tapwm)`.

## Unsafe code

Denied by default. Each of the nine exceptions states why it is sound:

- `src/state.rs`, `src/backend/tty.rs`: calls that Smithay and calloop require
- `src/capture/mod.rs`: copies screenshots into shared memory
- `src/timing.rs` (two): asks the graphics driver for times
- `src/memory.rs`, `tapui/src/memory.rs`: return memory to the system
- `tap-lock/src/pam.rs` (two): calls into PAM, only in the process that checks passwords

## Protocols

| Purpose | Protocol |
|---|---|
| Panels, launchers, wallpaper, on-screen keyboards | wlr-layer-shell |
| Background blur | ext-background-effect v1 |
| On-screen typing | virtual-keyboard |
| Input methods | input-method v2, text-input v3 |
| Window lists | wlr-foreign-toplevel-management, ext-foreign-toplevel-list |
| Workspaces | ext-workspace |
| Bringing a window to the front | xdg-activation |
| Dialogs | xdg-dialog, xdg-foreign v1 and v2 |
| Picture-in-picture | xx-pip v1 (experimental, from KWin) |
| Lock screen | ext-session-lock |
| Idle | ext-idle-notify, idle-inhibit |
| Screen off | wlr-output-power-management |
| Night light | wlr-gamma-control |
| Display settings | wlr-output-management, xdg-output |
| Screenshots and recording | wlr-screencopy, ext-image-copy-capture |
| Clipboard history and primary selection | wlr-data-control, ext-data-control, primary-selection |
| Rendering, scaling, cursor, decorations | linux-dmabuf, viewporter, fractional-scale, cursor-shape, xdg-decoration |
| Sandboxed apps | security-context |
| tap-shell | tapwm-bar v1 (private, changes between versions) |
| tap-lock | tapwm-lock v1 (private) |
