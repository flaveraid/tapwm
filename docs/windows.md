# Windows

Each window fills the screen. Windows sit side by side on a strip. After the last window comes an empty screen, or
[Home](home.md) with tap-shell; the next app opens there.

## Split view

Swipe up with three fingers, or press Super+S, to share the screen with the neighbouring window. Repeat to undo.
Drag the divider to resize.

Landscape: side by side. Portrait: one above the other. For side by side in portrait too:

```toml
vertical-split-in-portrait = false
```

A line marks the active window (`active-line-width`).

## Floating windows

Dialogs, file pickers, apps in `floating-apps`, and non-fullscreen windows with a fixed size smaller than the screen
float. All others go on the strip.

- **Move:** drag the handle above the window, or its title bar.
- **Close:** Super+Q, or swipe it up in the [overview](overview.md) (except floating windows over the empty screen).
- **Float or unfloat:** Super+F, or a gesture with the action `float`.

Floating windows stay with the window they opened over.

To always float an app, use [Settings](settings-app.md) > **Windows** > **Add app**, or its app ID:

```toml
floating-apps = ["org.gnome.Calculator"]
```

If an app added in Settings does not float, open it and add the entry marked "(open)".

App IDs, and why a window floats, are in the [log](troubleshooting.md#logs):

```sh
grep -a "New window\|Window changed" ~/.local/state/tapwm/tapwm.log
```

## Picture-in-picture

Videos stay in a corner, above all windows. They are hidden in the overview and on the lock screen.

- **Move:** drag the handle, or press Super+V for the next corner.
- **Resize:** pinch with two fingers, or drag an edge with the mouse.
- **Close:** use the button on the video, or touch the video and press Super+Q.
- **Move to another monitor:** touch the video, then swipe left or right with four fingers or press Super+Shift+M.

Apps need the experimental protocol `xx-pip-v1`:

| App | Support |
|---|---|
| Firefox 162 | Yes. Older versions may need `widget.wayland.experimental.pip.enabled` in `about:config` |
| Chromium 159 | No. Opens as a normal window |
| mpv and others | None known. Use Super+F |
