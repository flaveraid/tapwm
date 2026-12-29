# Overview

Shows all windows. Open it with a three-finger swipe down, a four-finger pinch in (pinch out closes it), a swipe in from
the left edge, or Super+Tab.

| Action | Touch or mouse | Keyboard |
|---|---|---|
| Browse | Slide sideways, scroll, or swipe sideways with three fingers | Left, Right |
| Go to a window | Tap it | Return, Escape (when no panel has focus; returns to the previous window if unmoved) |
| Close a window | Swipe it up | |
| Move a window | Hold it, or pull it down, then drag (or drag sideways in another monitor's area) | |
| Move to a [monitor](displays.md#external-monitors) | Drag it to the monitor's area | |
| Leave | Tap beside the windows, or repeat the gesture | Super+Tab |

Split pairs move together. Dialogs move with their window; floating windows over the empty screen are not shown.

## Buttons

| Button | Action |
|---|---|
| Pair with next | [Split the screen](windows.md#split-view) with the next window |
| Split apart | Give each window its own screen |
| Pin pair, Unpin pair | Add the pair to [Home](home.md#groups-and-pairs), or remove it. Requires tap-shell |

## Settings

[Settings](settings-app.md) > **Windows**, or:

```toml
[overview]
icons = true
names = "title"      # "app" or "none"
icon-size = 24
text-size = 14
icon-theme = ""      # default: the GTK icon theme
buttons = true
blur = false         # blur the wallpaper; uses more graphics power
```
