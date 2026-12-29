# Tray

Tray menus are part of the [bar](bar.md). Requires tap-shell.

- **Apps with a window:** right-click the bar item, or (under tapwm) tap the three dots on its
  [preview](bar.md#previews). A dot on the item means that the app wants attention, has unread notifications, or finished
  progress.
- **Apps without a window:** [control panel](control-panel.md) > **Running in the background**. Tap to click the icon,
  hold for its menu. Scrolling and middle-clicking work too.

## Pinned icons

Tray menu > **Pin tray icon to bar**. Tap an icon to click it (or open its menu if it has only a menu); hold or
right-click it for its menu and to unpin it.

Pinned icons use up to a quarter of the screen width. Their order is in `tap-shell/pinned-tray-icons` under
`$XDG_STATE_HOME` (default: `~/.local/state`), one name per line. Edit it while tap-shell is not running.

## X11 apps

Requires [xwayland-satellite](programs.md#x11-apps) (on compositors other than tapwm, `DISPLAY` must be set when
tap-shell starts). The menu has **Click the tray icon**, **Double-click the tray icon** and **Right-click the tray
icon**; the app does the rest. Most open their own menu on a right-click.

GTK 3 apps without an icon, or that crash, may need `GDK_BACKEND=x11`.

## Turn off

In `~/.config/tap-shell/config.toml`. Requires a restart of tap-shell.

```toml
tray = false
```
