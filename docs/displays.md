# Displays

## Rotation

The screen rotates with the tablet while no keyboard is attached, and resets upright when one attaches (with auto-rotate
on and unlocked). Requires `iio-sensor-proxy`:

```sh
sudo dnf install iio-sensor-proxy
```

- **Rotation lock:** Super+Shift+R, or the [control panel](control-panel.md).
- **Rotate by hand:** Super+R. The rotation stays until you turn the lock off.
- **Gestures:** actions `rotation-lock` and `rotate`.
- **Turn off:** `auto-rotate = false`.

## Scale

Chosen automatically. To set it, use [Settings](settings-app.md) > **Display**, or `scale = 2` (whole numbers,
requires a new login). Changes made with `wlr-randr` or a shell are lost when tapwm restarts.

## External monitors

By default, each monitor has its own strip of windows. New windows open on the screen last touched or clicked.

| Action | Touch | Keyboard |
|---|---|---|
| Next monitor | Tap beside the windows in its [overview](overview.md) area | Super+M |
| Move the window | Four-finger swipe left or right | Super+Shift+M |
| Move any window | Drag it in the overview | |
| Mirror or extend | | Super+P |

- The four-finger swipe takes the window on the tablet; on a touchpad, the monitor under the cursor if visible (otherwise
  the active window's monitor).
- Unplugging moves windows to the end of the tablet's strip. Strip windows (and their attached floats) return when the
  monitor is plugged in again, until tapwm restarts; picture-in-picture and empty-screen floating windows do not.
- The on-screen keyboard stays on the tablet and types into the active window on any screen.

```toml
[monitors]
mode = "extend"       # or "mirror"
position = "right"    # "left", "above" or "below"
scale = 1.5           # default: automatic
```

Gesture actions: `next-monitor`, `move-to-monitor`, `mirror`.

## Show touches

Shows a dot under each finger, also in screenshots and recordings:

```toml
show-touches = true
```

The on-screen keyboard and the lock screen show no dots. **Keys drawn by an app, such as a PIN pad, do.** Turn the
dots off before you use one in a recording.
