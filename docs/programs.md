# Other programs

tapwm handles the screen, input, gestures and windows. Other programs do the rest: [tap-shell](bar.md), a desktop
shell, or single programs.

## Desktop shells

In `~/.config/tapwm/config.toml`:

**[Noctalia](https://noctalia.dev)** 5.8

```toml
startup = ["noctalia"]
launcher = "noctalia msg panel-toggle launcher"
lock-command = "noctalia msg session lock || swaylock --indicator-idle-visible -c 1e1e1e"
```

**[Dux](https://duxlabs.dev)** 2.2 (formerly Dank Material Shell)

```toml
startup = ["dms run"]
launcher = "dms ipc call launcher toggle"
lock-command = "dms ipc call lock lock || swaylock --indicator-idle-visible -c 1e1e1e"
```

Keep `swaylock` installed. It takes over if the shell fails to lock.

To run Dux with systemd instead, leave it out of `startup`:

```sh
systemctl --user add-wants tapwm-session.service dms.service
```

In the shell, each workspace is one screen of the strip.

## Single programs

| Purpose | Program |
|---|---|
| [Wallpaper](themes.md#wallpaper) | `tap-shell`, `swaybg` |
| Notifications | `mako` |
| [Lock screen](lock-screen.md) | `swaylock`, `tap-lock` |
| [Idle](power.md#idle) | Built in, or `swayidle` with `wlopm` |
| Screenshots | `grim` |
| Clipboard history | `cliphist` with `wl-paste --watch` |
| Night light | `wlsunset` |
| Display scale and rotation | `wlr-randr` (add to `/etc/tapwm/programs.toml` if limits are on) |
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

The example `assets/programs.toml` allows `slurp`, `bemenu` and `wmenu` to be started by portals (`started-by-anyone =
true`); add `wofi`, `rofi`, or `started-by-anyone = true` on `fuzzel` if you use them.

If sharing fails without asking for a screen, that program is missing, or not in the list of
[program limits](limits.md).
