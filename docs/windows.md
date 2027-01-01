# Windows

Every regular window fills the screen on a horizontal scrolling strip. After the last window sits an empty slot—or [Home](home.md) when `tap-shell` runs—where the next app opens.

```toml
vertical-split-in-portrait = false
floating-apps = ["org.gnome.Calculator"]
```

## Split view

Swipe up with three fingers or press `Super+S` to share the screen with the next window. Repeat to undo, and drag the divider to resize.

- **Layout:** Side by side in landscape, stacked in portrait. Set `vertical-split-in-portrait = false` for side by side in portrait too.
- **Active indicator:** A line marks the focused window (`active-line-width`).

## Floating windows

Dialogs, file pickers, apps listed in `floating-apps`, and non-fullscreen windows with a fixed size smaller than the screen float above the strip. Floating windows stay attached to the window they opened over.

- **Move:** Drag the handle above the window or its title bar.
- **Close:** Press `Super+Q`, or swipe it up in the [overview](overview.md). Floating windows opened over the empty slot are not shown in the overview.
- **Toggle floating:** Press `Super+F`, or bind a gesture to `action = "float"`.

To find an app ID and see why a window floated, check the [log](troubleshooting.md#logs):

```sh
grep -a "New window\|Window changed" ~/.local/state/tapwm/tapwm.log
```
