# Overview

The overview zooms out to show every open window on the strip so you can jump, close, rearrange, or move windows between monitors. Open it with a three-finger swipe down, a four-finger pinch in, a swipe from the left edge, or `Super+Tab`.

```toml
[overview]
icons = true
names = "title"      # "app" or "none"
icon-size = 24
text-size = 14
icon-theme = ""      # empty uses the GTK icon theme
buttons = true
```

## Controls

| Action | Touch or mouse | Keyboard |
|---|---|---|
| Browse | Slide sideways, scroll, or three-finger swipe sideways | `Left`, `Right` |
| Jump to window | Tap it | `Return` opens the selected window. `Escape` returns to the previous window if you haven't moved the selection and no panel has focus |
| Close window | Swipe it up | |
| Move window | Hold or pull down, then drag (or drag sideways in another monitor's area) | |
| Move to [monitor](displays.md#external-monitors) | Drag it into that monitor's area | |
| Leave | Tap beside the windows, or repeat the opening gesture | `Super+Tab` |

**Icons:** A window shows the installed icon of its app. If there is none, it shows the one that the app sends (`xdg-toplevel-icon`), or else a generic icon.

Split pairs move together and dialogs move with their parent window. Floating windows over the empty slot are not shown.

## Buttons

| Button | Action |
|---|---|
| Pair with next | [Split the screen](windows.md#split-view) with the next window |
| Split apart | Give each window its own full-screen slot |
