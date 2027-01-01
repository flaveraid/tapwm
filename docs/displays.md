# Displays

`tapwm` handles screen rotation, scaling, external monitors, and touch-dot overlays. Configure monitor layout and scale in `~/.config/tapwm/config.toml`.

```toml
scale = 2

[monitors]
position = "right"    # "left", "above", or "below"
scale = 1.5           # default: automatic
```

## Rotation

The screen rotates automatically while no keyboard is attached and resets upright when one attaches (if auto-rotate is on and unlocked). Install `iio-sensor-proxy` first:

```sh
sudo dnf install iio-sensor-proxy
```

- **Rotation lock:** Press `Super+Shift+R` or toggle it in the [control panel](control-panel.md).
- **Rotate manually:** Press `Super+R` to rotate 90° and lock until you unlock rotation.
- **Gestures:** Bind actions `rotation-lock` and `rotate`.
- **Disable:** Set `auto-rotate = false`.

## Scale

`tapwm` picks a scale automatically. To override the tablet screen's scale, set `scale = 2` (whole numbers only; takes effect at next login).

## External monitors

Each monitor gets its own strip of windows. New windows open on whichever screen you touched or clicked last.

| Action | Touch | Keyboard |
|---|---|---|
| Focus next monitor | Tap beside the windows in its [overview](overview.md) area | `Super+M` |
| Move window | Four-finger swipe left or right | `Super+Shift+M` |
| Move any window | Drag it in the overview | |

- **Gesture target:** Four-finger swipes move the window on the tablet. On a touchpad, they move the window on the monitor under the pointer (or the active window's monitor).
- **Unplugging:** When you unplug a monitor, its windows move to the end of the tablet's strip. If you plug the monitor back in during the same session, those windows and any floating windows attached to them return to the monitor. Floating windows that were opened over the empty slot stay on the tablet.
- **Matching:** Monitors without a serial number must reconnect to the same port to reclaim their windows.
- **On-screen keyboard:** Stays on the tablet and types into whichever window has focus on any screen.
- **Gesture actions:** `next-monitor` and `move-to-monitor`.

## Show touches

Draw a dot under each finger—useful for demos and screen recordings:

```toml
show-touches = true
```

> **Warning:** Dots appear in screenshots and recordings. The on-screen keyboard and lock screen hide them, **but PIN pads drawn by apps still show dots**. Turn `show-touches` off before recording one.
