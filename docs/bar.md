# Bar

`tap-shell` is the optional touch shell for `tapwm`. It provides this bar, [Home](home.md), the [control panel](control-panel.md), and [notifications](notifications.md). The bar is a map of the window strip: each item is a window, two items placed directly next to each other with no gap are a split pair, and the last item is Home.

```toml
# ~/.config/tapwm/config.toml
startup = ["tap-shell"]
```

## Setup

1. Install `tap-shell`: [Fedora](install.md#fedora) or [from source](install.md#add-to-the-login-screen).
2. Add `startup = ["tap-shell"]` to `~/.config/tapwm/config.toml`.
3. Log out and back in.

## Gestures

Taps, holds, and horizontal slides go straight to `tap-shell` with no delay so the bar stays responsive. Swipe-up gestures, region swipes, two-finger region pinches, and three- or four-finger gestures follow [`tapwm`'s gesture settings](controls.md#custom-gestures).

| On the bar | Action |
|---|---|
| Tap an item | Go to that window |
| Flick left or right | Move to the next or previous window |
| Slide left or right | Move along the strip |
| Hold | Open [previews](#previews) |
| Swipe up | Open the launcher (uses `tapwm`'s bottom-edge gesture) |
| Two-finger swipe up | Show or hide the [on-screen keyboard](on-screen-keyboard.md) (uses `tapwm`'s bottom-edge gesture) |

## Previews

Hold the bar, or hold three fingers anywhere on the screen, to open window previews. Slide your finger to a window and lift (or lift first and tap one) to switch to it. You can also use the search field above the previews to find [apps and windows](home.md#search).

## Desktop layout

When a physical keyboard is attached, bar items show window names, and the clock and battery appear at the right end.

| Mouse | Action |
|---|---|
| Hover an item | Preview the window |
| Scroll | Move between windows |
| Right-click an item | Open a menu to close the window |
| Click the time | Open the [control panel](control-panel.md) |

## Shortcuts

The left end of the bar shows `Ctrl+C`, `Ctrl+V`, and `Ctrl+Z` by default. Tapping a shortcut sends those keys to the focused app (terminals receive `Ctrl+Shift+C` and `Ctrl+Shift+V` for copy and paste). Shortcuts that do not apply to the focused app appear dimmed.

Change the list in `~/.config/tap-shell/config.toml`:

```toml
shortcuts = ["Copy", "Paste", "Select all", "Esc", "Ctrl+Shift+T"]
```

To override the keys sent by named shortcuts (including rules for terminals or specific apps), edit [`tapwm`'s config](controls.md#send-shortcuts).

## Settings

Set these in `~/.config/tap-shell/config.toml`. Run `tap-shell --print-config` to see every option with comments. Bar colors can also [follow the wallpaper](themes.md).

| Setting | Default | Notes |
|---|---|---|
| `start-anywhere` | `true` | Let horizontal slides start anywhere along the bottom edge, not just on a bar item |
| `short-slides` | `true` | Switch windows every ~9 mm of finger movement instead of one full item width |
| `mode` | `"auto"` | Set `"tablet"` or `"desktop"` to force one layout instead of switching automatically |
| `icons` | `"color"` | `"themed"` recolors icons to match the bar |
| `icon-theme` | `""` | Icon theme name (leave empty to use the system default) |
| `shortcut-labels` | `"keys"` | Show `"keys"`, `"names"`, or `"icons"` on shortcut buttons (falls back when space is tight) |
| `desktop-shortcuts` | `true` | Show shortcut buttons in the desktop layout |
| `clock`, `tablet-clock` | `true`, `false` | Show the clock and battery in the desktop and tablet layouts |
| `hours` | `"auto"` | `"12"`, `"24"`, or `"auto"` (follows system locale) |
| `keyboard-button` | `true` | Show the on-screen keyboard button (only when `on-screen-keyboard` is set in `tapwm`) |

> **Note:** Windows of apps without an installed icon show the icon that the app sends, as in the [overview](overview.md).

## Requirements

`tap-shell` requires `tapwm` with `tapwm-bar-v1`, `wlr-layer-shell` v4, `wp-viewporter`, `wl-seat` v5, and `wl-compositor` v4 (`text-input` v3 is optional).
