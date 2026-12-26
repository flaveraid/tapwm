# Programs to use with tapwm

tapwm handles the screen, input, gestures and window placement. Everything else is up
to other programs: the launcher, panel, wallpaper, notifications, lock screen and so on.
You can pick a program for each, or use a [desktop shell](desktop-shells.md) that has them all.

## One program for each

These are examples. Others that use the same protocols should work too.

| For | Program |
|---|---|
| Wallpaper | `swaybg`, which tapwm starts itself if you [choose a picture](settings-app.md#wallpaper). Without one, the background is dark gray |
| Notifications | `mako` |
| Lock screen | `swaylock`, or `tap-lock` for touch, see [Lock screen](lock-screen.md) |
| Turning off the screen when idle | `swayidle` with `wlopm` |
| Screenshots | `grim` |
| Clipboard history | `cliphist` with `wl-paste --watch` |
| Night light | `wlsunset` |
| Display scale and rotation | `wlr-randr` |

For example, put this in the [settings file](settings.md) for a wallpaper, notifications, and
a screen that goes off after five minutes:

```toml
wallpaper = "~/tapwm/assets/wallpaper.jpg"
startup = [
    "mako",
    "swayidle -w timeout 300 'wlopm --off \"*\"' resume 'wlopm --on \"*\"'",
]
```

## X11 apps

Apps that only know X11, such as many games and older programs, need `xwayland-satellite`
0.7 or newer. On Fedora:

```sh
sudo dnf install xwayland-satellite
```

There is nothing to set up. tapwm starts it when the first such app opens, and gives
everything that it starts the right `DISPLAY`. Set `x11-command = ""` to turn this off.

## File pickers, dark mode and screen sharing

Apps ask xdg-desktop-portal for these. Install it with two of its helpers. On Fedora:

```sh
sudo dnf install xdg-desktop-portal xdg-desktop-portal-gtk xdg-desktop-portal-wlr bemenu
```

On Alpine and Void the packages have the same names. There is nothing to enable. When
tapwm starts on a console, it tells D-Bus which screen to use, and systemd, if there is
one, that a graphical session has started. The portal waits for both. Without systemd,
start tapwm with `dbus-run-session`, see [Without systemd](without-systemd.md).

Portals older than 1.22 also need a file that says which helper does what. Copy it from the
folder with the tapwm source:

```sh
mkdir -p ~/.config/xdg-desktop-portal
cp assets/tapwm-portals.conf ~/.config/xdg-desktop-portal/
```

### Sharing the screen

This also needs PipeWire, and a program with which you choose the screen to share. The portal
starts the first of these that it finds: `slurp`, `wmenu`, `wofi`, `rofi`, `bemenu`, and in
newer versions `fuzzel`. It skips `slurp` when the app could share single windows too, as
Firefox can, so have one of the others. Sharing a screen from Firefox was tried on one tablet,
with `bemenu`.

If the app says right away that sharing is not allowed, and nothing asked you to choose, that
program is probably missing. If you use [limits](limits.md), it can also be missing from the list.

### What recording costs

tapwm only gives a recording a new picture when something on the screen changed. Programs can
have it drawn straight into memory of the graphics card, which leaves the least to do for the
processor. Whether they do is up to them. For those that want it in main memory, tapwm draws
only what changed again, and copies only that if the program uses the newer of the two
protocols, ext-image-copy-capture. This was measured in a virtual machine without a real
graphics card, not on a tablet yet.

## Good to know

- A touch, key or click turns the screen on again and does nothing else.
- Of the display settings, only the scale and the rotation can be changed, and they are
  back to normal after a restart. `scale` in the settings file keeps the scale, but takes
  whole numbers only.
- Night light needs the real screen. It does not work when tapwm runs in a window.
- Not every app can use everything here, see [What apps may do](app-permissions.md). While
  the screen is locked, pictures only show the lock screen.
