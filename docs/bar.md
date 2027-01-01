# Bar

`tap-shell` is the optional touch shell for `tapwm`: this bar, [Home](home.md), the [control panel](control-panel.md), and [notifications](notifications.md). The bar maps the window strip—each item is a window, touching items are a split pair, and the last item is Home.

```toml
# ~/.config/tapwm/config.toml
startup = ["tap-shell"]
```

## Setup

1. Install `tap-shell`: [Fedora](install.md#fedora) or [from source](install.md#add-to-the-login-screen).
2. Add `startup = ["tap-shell"]` to `~/.config/tapwm/config.toml`.
3. Log out and back in.

## Gestures

Taps, holds, and horizontal slides go straight to `tap-shell` with no delay. Swipe-up, region swipes, two-finger region pinches, and three- or four-finger gestures follow [`tapwm`'s gesture settings](controls.md#custom-gestures).

| On the bar | Action |
|---|---|
| Tap an item | Go to that window |
| Flick left or right | Next or previous window |
| Slide left or right | Move along the strip |
| Hold | [Previews](#previews) |
| Swipe up | Launcher (uses `tapwm`'s bottom-edge gesture) |
| Two-finger swipe up | [On-screen keyboard](on-screen-keyboard.md) (uses `tapwm`'s bottom-edge gesture) |

## Previews

Hold the bar or hold three fingers anywhere to open previews. Slide to a window and lift—or lift and tap one—and use the search field above to find [apps and windows](home.md#search).

## Desktop layout

When a physical keyboard is attached, items show window names and the right end shows time and battery.

| Mouse | Action |
|---|---|
| Hover an item | Preview |
| Scroll | Move between windows |
| Right-click an item | Menu to close the window |
| Click the time | [Control panel](control-panel.md) |

## Shortcuts

The left end shows `Ctrl+C`, `Ctrl+V`, and `Ctrl+Z` by default. Tapping sends them to the focused app (terminals get `Ctrl+Shift+C` and `Ctrl+Shift+V`), and shortcuts the app lacks appear faint.

Change the list in `~/.config/tap-shell/config.toml`:

```toml
shortcuts = ["Copy", "Paste", "Select all", "Esc", "Ctrl+Shift+T"]
```

Override keys for named shortcuts (including terminal and per-app rules) in [`tapwm`](controls.md#send-shortcuts).

## Settings

Set these in `~/.config/tap-shell/config.toml`. Run `tap-shell --print-config` to see every option; colors can [follow the wallpaper](themes.md).

| Setting | Default | Notes |
|---|---|---|
| `start-anywhere` | `true` | Start slides anywhere along the bottom edge |
| `short-slides` | `true` | Move ~9 mm per window instead of one item width |
| `mode` | `"auto"` | Pin `"tablet"` or `"desktop"` layout |
| `icons` | `"color"` | `"themed"` matches bar colors |
| `icon-theme` | `""` | Icon theme name (empty uses system default) |
| `shortcut-labels` | `"keys"` | `"keys"`, `"names"`, or `"icons"` (falls back when crowded) |
| `desktop-shortcuts` | `true` | Show shortcuts in desktop layout |
| `clock`, `tablet-clock` | `true`, `false` | Show time and battery in desktop / tablet layouts |
| `hours` | `"auto"` | `"12"`, `"24"`, or `"auto"` |
| `keyboard-button` | `true` | Show the on-screen keyboard button (when `on-screen-keyboard` is set) |

## Requirements

`tap-shell` requires `tapwm` with `tapwm-bar-v1`, `wlr-layer-shell` v4, `wp-viewporter`, `wl-seat` v5, and `wl-compositor` v4 (`text-input` v3 is optional).
