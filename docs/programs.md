# Other programs

`tapwm` handles screens, input, gestures, and windows. Pair it with [`tap-shell`](bar.md) or standalone Wayland tools that use the same [protocols](development.md#protocols).

```sh
sudo dnf install xwayland-satellite xdg-desktop-portal xdg-desktop-portal-gtk xdg-desktop-portal-wlr bemenu
```

## Standalone tools

| Purpose | Recommended tool |
|---|---|
| [Wallpaper](themes.md#colors-from-the-wallpaper) | `swaybg` |
| Notifications | `mako` |
| Lock screen | `swaylock` |
| [Idle](power.md#idle) | Built-in, or `swayidle` with `wlopm` |
| Screenshots | `grim` |
| Clipboard history | `cliphist` with `wl-paste --watch` |
| Night light | `wlsunset` |
| [Input methods](on-screen-keyboard.md#input-methods) | `fcitx5` |

## X11 apps

Install `xwayland-satellite` 0.7 or newer; `tapwm` launches it on demand. Set `x11-command = ""` in `~/.config/tapwm/config.toml` to disable X11 support.

Version 0.8.1 or newer also lets X11 apps use explicit GPU sync, which prevents flicker with some graphics drivers.

## File pickers, dark mode, and screen sharing

Install `xdg-desktop-portal`, `xdg-desktop-portal-gtk`, `xdg-desktop-portal-wlr`, and a chooser like `bemenu` (same package names on Alpine and Void).

- **Without systemd:** Start `tapwm` with [`dbus-run-session`](without-systemd.md#start).
- **Source installs with portals older than 1.22:** Copy the portal config manually:

  ```sh
  mkdir -p ~/.config/xdg-desktop-portal
  cp assets/tapwm-portals.conf ~/.config/xdg-desktop-portal/
  ```

### Screen sharing

Screen sharing needs PipeWire and a picker (`slurp`, `wmenu`, `wofi`, `rofi`, `bemenu`, or `fuzzel` on newer portals). Apps that can share individual windows (like Firefox) do not need `slurp`.

If sharing fails without prompting for a screen, one of those picker programs is missing.
