# Turning the screen

With `iio-sensor-proxy` installed, the screen turns along with the tablet while no
keyboard is attached. With a keyboard, it goes back to normal. On Fedora:

```sh
sudo dnf install iio-sensor-proxy
```

Without systemd, the service has to be started like any other, and may only accept
programs of a user that logged in through elogind.

In portrait mode, two windows that share the screen are [one above the
other](controls.md#two-windows-on-the-screen).

## Keep it, or turn it by hand

Super+Shift+R keeps the screen as it is, for example to read in bed, and lets it turn
again. Super+R turns it by hand, also without a sensor. A turn made by hand, or in the
display settings of a shell, stays until you press Super+Shift+R. For a gesture, use the
actions `rotation-lock` and `rotate` in the settings file:

```toml
[[gesture]]
fingers = 3
swipe = "down"
edge = "top"
action = "rotation-lock"
```

Set `auto-rotate = false` if it should never turn by itself.
