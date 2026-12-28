# Tray

Tray menus are part of the [bar](bar.md). Requires tap-shell.

- **Apps with a window:** right-click the bar item, or tap the three dots on its [preview](bar.md#previews). A dot on
  the item means that the app wants attention.
- **Apps without a window:** [control panel](control-panel.md) > **Running in the background**. Tap to click the icon,
  hold for its menu. Scrolling and middle-clicking work too.

## Pinned icons

Tray menu > **Pin tray icon to bar**. Tap an icon to click it; hold or right-click it for its menu and to unpin it.

Pinned icons use up to a quarter of the screen width. Their order is in
`~/.local/state/tap-shell/pinned-tray-icons`, one name per line. Edit it while tap-shell is not running.

## X11 apps

Requires [xwayland-satellite](programs.md#x11-apps). The menu has **Click**, **Double-click** and **Right-click the
tray icon**; the app does the rest. Most open their own menu on a right-click.

GTK 3 apps without an icon, or that crash, may need `GDK_BACKEND=x11`.

## Turn off

In `~/.config/tap-shell/config.toml`. Requires a restart of tap-shell.

```toml
tray = false
```
