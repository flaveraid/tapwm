# Development

## Layout

| Path | Contents |
|---|---|
| `src/` | tapwm, the compositor |
| `tap-shell/` | Bar, Home, control panel, notifications |
| `tapboard/` | On-screen keyboard |
| `tapdraw/` | Shared code: fonts, icons, installed apps, editing and watching settings files |
| `tapui/` | Settings, painting, keys and clock of tap-shell |
| `tap-gesture/` | Shared gesture schema, validation, and touch physics primitives |
| `protocols/` | Protocols that Smithay does not have |
| `assets/` | Default settings, matugen templates, wallpaper, desktop files |
| `packaging/` | [Fedora package](packaging.md) |

### tapwm

| File in `src/` | Purpose |
|---|---|
| `state.rs` | Main loop, and `App`, which connects the parts |
| `frames.rs` | When screens are drawn, and when windows draw their next frame |
| `client.rs` | Programs that are connected |
| `handlers.rs`, `protocols.rs` | Wayland protocols; what Smithay keeps for them |
| `input/` | Input routing (`mod.rs`), fingers (`touch.rs`), mouse (`pointer.rs`), pen (`pen.rs`), touchpad (`touchpad.rs`), grabs (`grabs.rs`), gestures, shortcuts and commands (`dispatch.rs`) |
| `gesture/` | Gesture recognition; decides which touches apps get (`mod.rs`), pinches (`pinch.rs`), touchpads (`touchpad.rs`) |
| `scene.rs` | What a screen shows: all that drawing gets from the rest |
| `render.rs` | Turns a scene into things to draw |
| `backend/` | Screen (`tty/`), desktop window, and in-memory for tests |
| `backend/tty/` | Session and drawing (`mod.rs`), monitors that are plugged in (`monitors.rs`), input devices (`devices.rs`) |
| `settings.rs` | The settings in use: command line, files and colors |
| `reload.rs` | Using the settings files, now and whenever they change |
| `config/` | Reading the settings file (`mod.rs`), its gestures (`gestures.rs`) and keys (`keys.rs`) |
| `colors.rs` | Reading `colors.toml` |
| `problems.rs` | Shows mistakes in the settings on the screen |
| `strip/` | Window positions: pages and focus (`mod.rs`), drags and springs (`motion.rs`), windows that change place (`rearrange.rs`) |
| `floating.rs`, `foreign.rs` | Floating windows; dialogs of other programs |
| `overview/` | Overview: its windows and row (`mod.rs`), places for screenfuls (`layout.rs`), taps and dragging windows (`press.rs`) |
| `overview_buttons.rs`, `labels.rs` | Buttons, icons and names in the overview |
| `activation.rs` | Which programs may bring a window to the front |
| `monitors/` | All screens (`all.rs`), what one does by itself (`monitor.rs`), and plugging them in (`mod.rs`) |
| `rotation.rs`, `screen.rs` | Rotation; screen off and night light |
| `wallpaper.rs` | Has the `wallpaper-program` show the wallpaper, runs `wallpaper-after` |
| `animation.rs`, `panels.rs`, `closing.rs` | Animation settings; panels; closed windows |
| `layers.rs`, `toplevels.rs` | Panels and window list for shells |
| `bar.rs` | Moves windows for tap-shell and draws previews |
| `shortcuts.rs`, `shortcut_label.rs` | Shortcuts sent by gestures and the bar, and their label |
| `keyboards.rs`, `text_input.rs` | Keyboard detaching; when the on-screen keyboard shows |
| `virtual_keyboard.rs`, `input_method.rs` | On-screen typing, input methods |
| `lock.rs` | Lock screen |
| `watcher.rs` | Ends the login if tapwm dies while locked |
| `sleep.rs`, `idle.rs`, `power_button.rs` | Sleep and cover, idle, power button |
| `sandbox.rs`, `start.rs` | App permissions, launching commands |
| `capture/`, `touches.rs` | Screenshots and recording (`wlr.rs`, `ext.rs`); show touches |
| `session.rs`, `x11.rs` | D-Bus and systemd session; X11 apps |

**Several screens:** `App::monitors` holds all screens, and knows which one is in use (it has the keyboard and gets new
windows), which is the tablet's (fingers touch it) and which has the mouse pointer. There is no current screen: code
asks for the one it means, such as `monitors.tablet()` or `monitors.holding(&window)`. What only concerns one screen is
a method of `Monitor`, also where it is in the module of its feature, such as `floating.rs`. It gets what it needs from
outside, such as the time or a setting, as arguments, or keeps it from `Monitor::set_timings`. What reads more than that
takes a `&Monitor`, and what changes more takes a `MonitorId`, which does nothing if that screen is gone. Coordinates
start at the corner of each screen. Only the pointer has one position across all screens.

**One type per job:** what belongs to one job is in a type of its own, such as `Input` (fingers, mouse, touchpad and
keys), `Settings` or `Lock`. What only needs that type is a method of it, and what connects several is a method of `App`.
A new job gets a new type, and `App` one field for it.

**Drawing:** `App::scene` gives the backend and a read-only `Scene` of one screen at one moment. Drawing and recording
get only that, never `App`. A backend changes nothing outside itself: it returns what became of the frame (`Drawn`), and
`frames.rs` plans the next one. What drawing newly needs to know becomes a field of `Scene`.

**At rest:** no repeating timers. Settings files are watched, and frames for windows off screen are only sent after
one of them has drawn.

### tap-shell

tapwm moves the windows and Home, and draws the previews. tap-shell draws the bar and tells tapwm where the strip should
be, over the `tapwm-bar-v1` protocol. If tap-shell crashes, tapwm restores the windows.

Each picture is a list of shapes, text and icons. Only rows that differ from the last picture are painted.

| File in `tap-shell/src/` | Purpose |
|---|---|
| `view.rs` | Combines everything for one screen |
| `preview.rs` | When the preview under the mouse comes and goes |
| `backend.rs` | Backend interface, types, and capability flags |
| `wayland/`, `protocol.rs` | Connection to tapwm (`wayland/tapwm.rs` for `tapwm-bar-v1`) |
| `map.rs`, `pills.rs` | Positions of bar items and shortcuts |
| `touch.rs` | Touch |
| `draw/` | Painting |
| `card.rs`, `popup.rs`, `sheet.rs` | Temporary surfaces, and window menus |
| `home/` | Home: search bar, pinned apps, and all-apps grid |
| `page.rs`, `finder.rs`, `launch.rs` | Home and search surfaces, search, starting apps |
| `panel/` | Control panel and power menu; `services.rs` starts the services below and passes their news and changes on |
| `sound.rs` | Volume, microphones and their devices, through libpulse |
| `brightness/` | Brightness of the built-in screen through the kernel's backlight files, and of monitors over DDC/CI |
| `system.rs` | Sleep, restart and power off, through logind |
| `wifi.rs` | Wi-Fi, through NetworkManager |
| `bluetooth.rs` | Bluetooth, through BlueZ |
| `profiles.rs` | Power profiles, through power-profiles-daemon or TuneD |
| `show_keys.rs` | Auto keyboard |
| `notices/`, `bubble.rs` | Notifications |
| `bus.rs` | Shared D-Bus code |

### tapboard

| File in `tapboard/src/` | Purpose |
|---|---|
| `wayland.rs` | Connection to the compositor, touches and virtual keyboard |
| `board.rs` | Key presses and releases |
| `layout.rs`, `characters.rs`, `menu.rs` | Key layouts, characters and held-key menus |
| `draw.rs`, `picture.rs` | Painting the keyboard, pixels and shapes |
| `config.rs`, `languages.rs` | Settings, letters of each language |

### tapui

Only tap-shell uses this. It keeps painting and settings apart from the logic of the bar. tapdraw is below it.

| File in `tapui/src/` | Purpose |
|---|---|
| `config.rs` | Settings of tap-shell |
| `canvas.rs`, `labels.rs`, `buffers.rs` | Painting, text, picture memory |
| `keys.rs`, `motion.rs`, `rect.rs`, `text.rs` | Keyboard, springs, places, search text |
| `clock.rs` | Time and battery |

`buffers`, `clock` and `keys` are behind Cargo features so consumers only pull in what they use.

### tap-gesture

| File in `tap-gesture/src/` | Purpose |
|---|---|
| `schema.rs` | Shared directions, edges, pinches, triggers, places, action metadata, and validation |
| `physics.rs` | Shared touch constants, velocity trackers, `DragGate`, `Momentum`, and `Spring` |

`serde` is behind a Cargo feature so `tap-gesture` has zero required dependencies for `tap-shell`.

### tapdraw

| File in `tapdraw/src/` | Purpose |
|---|---|
| `lib.rs` | Painting icons and text (`Painter`) |
| `icons.rs`, `apps.rs` | App icons and names; installed apps |
| `edid.rs` | Name and serial number of a monitor |
| `fonts.rs` | Finding and sharing fonts |
| `keys.rs` | Keyboard shortcuts as text |
| `settings.rs` | Changing single lines in settings files |
| `watch.rs` | Notices changed files (inotify) |
| `folders.rs` | Where programs keep their files |
| `portal.rs` | Desktop color scheme from the settings portal (behind `portal` feature) |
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

- `src/state.rs`, `src/backend/tty/mod.rs`: calls that Smithay and calloop require
- `src/capture/mod.rs`: copies screenshots into shared memory

## Protocols

| Purpose | Protocol |
|---|---|
| Panels, launchers, wallpaper, on-screen keyboards | wlr-layer-shell |
| On-screen typing | virtual-keyboard |
| Input methods | input-method v2, text-input v3 |
| Window lists | wlr-foreign-toplevel-management, ext-foreign-toplevel-list |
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
