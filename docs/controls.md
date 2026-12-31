# Gestures and shortcuts

## Touchscreen

| Gesture | Action |
|---|---|
| Three-finger swipe left or right | Move between windows |
| Three-finger swipe up | [Split the screen](windows.md#split-view), or undo it |
| Three-finger swipe down | [Overview](overview.md) |
| Three-finger hold | [Previews](bar.md#previews) (tap-shell) |
| Four-finger pinch in or out | Open or close the overview |
| Four-finger tap | Terminal |
| Four-finger swipe up | Launcher |
| Four-finger swipe left or right | Move the window to the next [monitor](displays.md#external-monitors) |
| Four-finger swipe down from the top edge | Lock |
| Swipe in from the left edge | Overview |
| Swipe down from the top edge | [Control panel](control-panel.md) (tap-shell) |
| Swipe up from the bottom edge | Launcher |
| Two-finger swipe up from the bottom edge | [On-screen keyboard](on-screen-keyboard.md) |

On the [bar](bar.md#gestures) of tap-shell, taps, holds, and horizontal slides go straight to the bar with no delay;
bottom-edge swipes, region swipes and two-finger region pinches, and three- or four-finger gestures use these settings.

All other touches with one or two fingers go to the app.

## Pen

Apps that support pens get pressure, tilt, the eraser and the buttons on the pen. For other apps, the bar and tapwm's
own controls, the pen is a mouse: the tip is the left button, and the buttons on the pen are right and middle.

A pen never starts a gesture. It always works on the tablet's own screen.

## Touchpad

Swipes, pinches and holds with three or four fingers work as on the touchscreen. Edge swipes and regions do not.
A four-finger tap must lift within 0.3 seconds.

In the [overview](overview.md), a three-finger swipe left or right passes several windows. A swipe down that opens
the overview can turn sideways without lifting, on both the touchscreen and the touchpad.

## Keyboard

| Shortcut | Action |
|---|---|
| Super+Left, Super+Right | Move between windows |
| Super+Tab | Overview |
| Super+S | [Split the screen](windows.md#split-view), or undo it |
| Super+F | [Float](windows.md#floating-windows) the window, or undo it |
| Super+Q | Close the window |
| Super+Return | Terminal |
| Super+D | Launcher |
| Super+C | [Control panel](control-panel.md) (tap-shell) |
| Super+K | On-screen keyboard |
| Super+R | [Rotate](displays.md#rotation) by 90° and lock the rotation |
| Super+Shift+R | Rotation lock |
| Super+M | Next [monitor](displays.md#external-monitors) |
| Super+Shift+M | Move the window to the next monitor |
| Super+L | Lock |
| Super+Shift+E | Quit |
| Volume up, Volume down, Mute | Change or mute volume (`wpctl`) |
| Ctrl+Alt+F1 to F12 | Switch virtual terminal |

These also work from the on-screen keyboard: tap Super, then the key. When running nested in a window, `Super`
shortcuts without `Alt` use `Alt` instead.

## Custom keys

Override and add shortcuts in `~/.config/tapwm/config.toml` with `[[key]]`:

```toml
[[key]]
keys = "Volume up"
run = "wpctl set-volume -l 1 @DEFAULT_AUDIO_SINK@ 5%+"

[[key]]
keys = "Super+Q"
action = "none" # turn off a default
```

- `action` accepts the same actions as gestures (including `sleep`, `power-menu`, `screen-off` and `power-off`), except
  `scroll` and `previews`. A binding can also use `run = "..."` or [send a shortcut](#send-shortcuts).
- Setting `keys = "Power"` to `action = "none"` also sets `power-button = "nothing"`.
- `when-locked = true` lets a binding run on the lock screen. `on-screen-keyboard`, `lock`, `sleep`, `power-menu`,
  `screen-off` and `power-off` default to `true`, as do volume, media and `Power` keys when using `run = "..."`.
- `Ctrl+Alt+F1` to `F12` always switch virtual terminals.
- `tapwm --print-config` lists all default keybindings.

## Custom gestures

In `~/.config/tapwm/config.toml`:

```toml
[[gesture]]
fingers = 3
swipe = "down"
action = "close-window"
```

Triggers use `swipe`, `pinch = "in" | "out"`, `tap = true`, or `hold = true` (required for `previews`). `action =
"none"` turns a default gesture off. `tapwm --print-config` lists all gestures and actions. A gesture can also run a
command (`run = "..."`) or [send a shortcut](#send-shortcuts).

## Gesture regions

A region is a part of the screen with its own gestures. These take precedence over edge and full-screen gestures.
Position and size are percentages.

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

- One- and two-finger gestures only work in a region or from an edge.
- In regions that use them, other touches reach apps with a short delay.
- On the bar of tap-shell, region swipes and two-finger region pinches can take over from the bar, while taps and holds
  go straight to the bar with no delay.

## Send shortcuts

`shortcut` is a named shortcut, such as `"Paste"`, or any keys, such as `"Ctrl+Shift+T"` or `"F5"`. A label at the
fingers shows what was sent, or why nothing was sent. It does not confirm what the app did.

Named shortcuts can have other keys in terminals and in single apps:

```toml
[[shortcut]]
name = "Copy"
keys = "Ctrl+C"
terminal = "Ctrl+Shift+C"
apps = { "org.gnu.emacs" = "Alt+W" }
```

The [bar](bar.md#shortcuts) uses the same shortcuts.
