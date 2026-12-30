# Other programs

tapwm handles the screen, input, gestures and windows. Other programs do the rest: [tap-shell](bar.md) or single
programs.

## Single programs

| Purpose | Program |
|---|---|
| [Wallpaper](themes.md#wallpaper) | `swaybg` |
| Notifications | `mako` |
| Lock screen | `swaylock` |
| [Idle](power.md#idle) | Built in, or `swayidle` with `wlopm` |
| Screenshots | `grim` |
| Clipboard history | `cliphist` with `wl-paste --watch` |
| Night light | `wlsunset` |
| [Input methods](input-methods.md) | `fcitx5` |

Programs that use the same [protocols](development.md#protocols) should work too.

## X11 apps

Install `xwayland-satellite` 0.7 or newer. tapwm starts it when needed. To turn it off: `x11-command = ""`.

```sh
sudo dnf install xwayland-satellite
```

## File pickers, dark mode and screen sharing

Install the portals. The packages have the same names on Alpine and Void.

```sh
sudo dnf install xdg-desktop-portal xdg-desktop-portal-gtk xdg-desktop-portal-wlr bemenu
```

- Without systemd, start tapwm with [`dbus-run-session`](without-systemd.md#start).
- From source, with portals older than 1.22:

  ```sh
  mkdir -p ~/.config/xdg-desktop-portal
  cp assets/tapwm-portals.conf ~/.config/xdg-desktop-portal/
  ```

### Screen sharing

Requires PipeWire and a program to choose the screen: `slurp`, `wmenu`, `wofi`, `rofi`, `bemenu`, or `fuzzel` with
newer portals. `slurp` is not used when the app can also share single windows, as in Firefox.

If sharing fails without asking for a screen, that program is missing.
