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

### Mode, position, and clamshell mode

`tapwm` implements `wlr-output-management` (v3) so trusted tools such as `wlr-randr` and `kanshi` can change resolution, refresh rate, position, scale, rotation, and enabled state:

```sh
wlr-randr --output HDMI-A-1 --mode 1920x1080@60 --pos 1368,0 --scale 1
wlr-randr --output eDP-1 --off
```

- **Saved profiles:** Use `kanshi` (or another display daemon) to apply monitor layouts automatically on connect, disconnect, or lid switch.
- **Safety:** Disabling the last enabled screen is rejected. If you unplug the last enabled monitor in clamshell mode, `tapwm` re-enables the remaining screen.
- **Rotation sensor:** Setting a transform through `wlr-output-management` locks auto-rotation until you unlock it.
- **Config reloads:** Changing `[monitors]` `position` in `config.toml` resets runtime positions to auto-placement.
- **Sandboxed apps:** Blocked behind `security-context`.

- **Lid close:** While an external monitor is enabled, `tapwm` leaves it on and unlocked when the lid closes. Configure `systemd-logind` (`HandleLidSwitchDocked=ignore` or `HandleLidSwitchExternalPower=ignore`) to prevent suspend.
- **Auto-placement:** Moving one screen to `0,0` with `wlr-randr` shifts any auto-placed screen beside it so they do not overlap.

> **Warning:** Switching to another text VT lets the kernel framebuffer console (`fbcon`) temporarily light up connected screens, including disabled ones. Switching back to `tapwm` resets connectors and restores your disabled screens.

## Show touches

Draw a dot under each finger—useful for demos and screen recordings:

```toml
show-touches = true
```

> **Warning:** Dots appear in screenshots and recordings. The on-screen keyboard and lock screen hide them, **but PIN pads drawn by apps still show dots**. Turn `show-touches` off before recording one.
