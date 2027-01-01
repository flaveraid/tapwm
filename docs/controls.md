# Gestures and shortcuts

`tapwm` maps touchscreen gestures, touchpad gestures, pen input, and keyboard shortcuts to window actions, shell commands, or app shortcuts. Override or disable any default in `~/.config/tapwm/config.toml` and check all built-in bindings with `tapwm --print-config`.

```toml
[[gesture]]
fingers = 3
swipe = "down"
action = "close-window"

[[key]]
keys = "Volume up"
run = "wpctl set-volume -l 1 @DEFAULT_AUDIO_SINK@ 5%+"
```

## Touchscreen

All one- and two-finger touches outside edges and regions go straight to the app.

| Gesture | Action |
|---|---|
| Three-finger swipe left or right | Move between windows |
| Three-finger swipe up | [Split the screen](windows.md#split-view), or undo it |
| Three-finger swipe down | [Overview](overview.md) |
| Three-finger hold | [Previews](bar.md#previews) (`tap-shell`) |
| Four-finger pinch in or out | Open or close the overview |
| Four-finger tap | Open terminal |
| Four-finger swipe up | Open launcher |
| Four-finger swipe left or right | Move window to next [monitor](displays.md#external-monitors) |
| Four-finger swipe down from top edge | Lock screen |
| Swipe in from left edge | Overview |
| Swipe down from top edge | [Control panel](control-panel.md) (`tap-shell`) |
| Swipe up from bottom edge | Open launcher |
| Two-finger swipe up from bottom edge | [On-screen keyboard](on-screen-keyboard.md) |

On the [bar](bar.md#gestures), taps, holds, and horizontal slides go straight to `tap-shell` with no delay. Bottom-edge swipes, region swipes, two-finger region pinches, and three- or four-finger gestures follow the bindings here.

## Pen

Apps with tablet support receive pressure, tilt, eraser, and button events. Other apps, the bar, and `tapwm` controls treat the pen as a mouse: tip is left click, and barrel buttons are right and middle click.

A pen never starts a gesture and always targets the tablet's built-in screen.

## Touchpad

Three- and four-finger swipes, pinches, and holds match the touchscreen defaults. Edge swipes and regions do not apply to touchpads.

- **Four-finger tap:** Must lift within 0.3 seconds.
- **Overview gestures:** A three-finger swipe left or right passes several windows at once. Swiping down to open the overview can turn sideways without lifting on both touchscreen and touchpad.

## Keyboard

These shortcuts also work from the on-screen keyboard: tap `Super`, then the second key. When running nested in a window, `Super` shortcuts without `Alt` use `Alt` instead.

| Shortcut | Action |
|---|---|
| `Super+Left`, `Super+Right` | Move between windows |
| `Super+Tab` | Overview |
| `Super+S` | [Split the screen](windows.md#split-view), or undo it |
| `Super+F` | [Float](windows.md#floating-windows) the window, or undo it |
| `Super+Q` | Close the window |
| `Super+Return` | Open terminal |
| `Super+D` | Open launcher |
| `Super+C` | [Control panel](control-panel.md) (`tap-shell`) |
| `Super+K` | On-screen keyboard |
| `Super+R` | [Rotate](displays.md#rotation) 90° and lock rotation |
| `Super+Shift+R` | Toggle rotation lock |
| `Super+M` | Focus next [monitor](displays.md#external-monitors) |
| `Super+Shift+M` | Move window to next monitor |
| `Super+L` | Lock screen |
| `Super+Shift+E` | Quit `tapwm` |
| `Volume up`, `Volume down`, `Mute` | Change or mute volume (`wpctl`) |
| `Ctrl+Alt+F1` to `F12` | Switch virtual terminal |

## Custom keys

Override or add shortcuts with `[[key]]`:

```toml
[[key]]
keys = "Super+Q"
action = "none" # turn off a default
```

- **Actions:** Accepts the same actions as gestures (including `sleep`, `power-menu`, `screen-off`, and `power-off`), except `scroll` and `previews`. You can also use `run = "..."` or [send a shortcut](#send-shortcuts).
- **Power key:** Setting `keys = "Power"` to `action = "none"` also sets `power-button = "nothing"`.
- **Lock screen:** Set `when-locked = true` to run a binding while locked. `on-screen-keyboard`, `lock`, `sleep`, `power-menu`, `screen-off`, and `power-off` default to `true`, as do volume, media, and `Power` keys using `run = "..."`.
- **Reserved:** `Ctrl+Alt+F1` to `F12` always switch virtual terminals.

## Custom gestures

Triggers accept `swipe`, `pinch = "in" | "out"`, `tap = true`, or `hold = true` (required for `previews`). Set `action = "none"` to turn a default gesture off, or use `run = "..."` / `shortcut = "..."`.

## Gesture regions

Regions define percentages of the screen with their own gestures and take priority over edge and full-screen gestures:

```toml
[[region]]
name = "bottom-left"
x = 0
y = 80
width = 20
height = 20

[[gesture]]
region = "bottom-left"
fingers = 2
tap = true
shortcut = "Paste"
```

- **Finger count:** One- and two-finger gestures only work inside a region or from an edge.
- **Touch delay:** Inside regions that bind one- or two-finger gestures, app touches wait briefly for gesture disambiguation.
- **Over the bar:** Region swipes and two-finger region pinches can take over from `tap-shell`; taps and holds go straight to the bar.

## Send shortcuts

Set `shortcut` to a named shortcut (like `"Paste"`) or raw keys (like `"Ctrl+Shift+T"` or `"F5"`). A label at your fingers shows what was sent or why nothing was sent, though it cannot confirm how the app reacted.

Named shortcuts can override keys in terminals and specific apps:

```toml
[[shortcut]]
name = "Copy"
keys = "Ctrl+C"
terminal = "Ctrl+Shift+C"
apps = { "org.gnu.emacs" = "Alt+W" }
```

The [bar](bar.md#shortcuts) reads the same `[[shortcut]]` entries.
