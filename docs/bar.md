# Bar

tap-shell is the touch shell of tapwm: this bar, [Home](home.md), the [control panel](control-panel.md),
[notifications](notifications.md) and the [tray](tray.md). It is optional and requires tapwm (`tapwm-bar-v1`,
`wlr-layer-shell` v4, `wp-viewporter`, `wl-seat` v5, `wl-compositor` v4; optional `text-input` v3).

The bar is a map of the strip. Each item is a window; the last one is Home. The two windows of a split pair touch.

## Setup

1. Install it: [Fedora](install.md#fedora), or [from source](install.md#add-to-the-login-screen).
2. Add it to `~/.config/tapwm/config.toml`, then log out and in:

   ```toml
   startup = ["tap-shell"]
   ```

If you also run a [desktop shell](programs.md#desktop-shells), turn off its bottom bar and its notifications.

## Gestures

| On the bar | Action |
|---|---|
| Tap an item | Go to that window |
| Flick left or right | Next or previous window |
| Slide left or right | Move along the strip |
| Hold | [Previews](#previews) |
| Swipe up | Launcher (configured by tapwm's bottom-edge gesture) |
| Two-finger swipe up | [On-screen keyboard](on-screen-keyboard.md) (configured by tapwm's bottom-edge gesture) |

Taps, holds, and horizontal slides go straight to the bar with no delay. Swipe-up, region swipes and
two-finger region pinches, and three- or four-finger gestures starting on the bar use
[tapwm's gesture settings](controls.md#custom-gestures).

## Previews

Hold the bar or hold three fingers anywhere. Slide to a window and lift, or lift and tap one. The search
field above finds [apps and windows](home.md#search). The button with three dots opens the [tray menu](tray.md) of the
app.

## Desktop layout

Active while a keyboard is attached. Items show window names, and the time and battery are at the right end.

| Mouse | Action |
|---|---|
| Point at an item | Preview |
| Scroll | Move between windows |
| Right-click an item | Window and [tray menu](tray.md) |
| Click the time | [Control panel](control-panel.md) |

## Shortcuts

The left end has Ctrl+C, Ctrl+V and Ctrl+Z. A tap sends the keys to the active app. In terminals, copy and
paste send Ctrl+Shift+C and Ctrl+Shift+V. Shortcuts that the app does not have are faint.

Change them in `~/.config/tap-shell/config.toml`:

```toml
shortcuts = ["Copy", "Paste", "Select all", "Esc", "Ctrl+Shift+T"]
```

Keys of named shortcuts, also for terminals and single apps, are [set in tapwm](controls.md#send-shortcuts).

## Settings

In `~/.config/tap-shell/config.toml`:

| Setting | Default | |
|---|---|---|
| `start-anywhere` | `true` | Start slides anywhere on the bottom edge |
| `short-slides` | `true` | About 9 mm per window, instead of the width of an item |
| `mode` | `"auto"` | `"tablet"` or `"desktop"` to fix the layout |
| `icons` | `"color"` | `"themed"` for the colors of the bar |
| `icon-theme` | `""` | Icon theme name (empty: system default) |
| `shortcut-labels` | `"keys"` | `"keys"`, `"names"`, or `"icons"` (falls back when crowded) |
| `desktop-shortcuts` | `true` | Show shortcuts in the desktop layout |
| `clock`, `tablet-clock` | `true`, `false` | Time and battery in the desktop and tablet layouts |
| `hours` | `"auto"` | `"12"`, `"24"`, or `"auto"` |
| `keyboard-button` | `true` | Button for the on-screen keyboard (with `on-screen-keyboard` set) |

`tap-shell --print-config` lists all settings. Colors can [follow the wallpaper](themes.md).
