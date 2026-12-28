# Power

Set these in [Settings](settings-app.md) > **Power** and **Locking**, or in `~/.config/tapwm/config.toml`.
Sleep and power off require systemd-logind or elogind.

## Power button

```toml
power-button = "sleep"
```

| Value | Short press |
|---|---|
| `"sleep"` | Sleep. [Locks first](lock-screen.md#sleep-and-cover) |
| `"power-menu"` | [Power menu](control-panel.md#power-menu) of tap-shell; otherwise sleep |
| `"lock"` | Lock |
| `"screen-off"` | Turn off the screen **without locking** |
| `"power-off"` | Power off **immediately, without asking** |
| `"nothing"` | Nothing |

- While the screen is off, a press only turns it on.
- Presses of 2 seconds or more are ignored.
- While tapwm runs, this overrides `HandlePowerKey` in `logind.conf`.
- With seatd only, other programs such as acpid may also react to the button.
- For a custom command or shortcut, override it with `[[key]]` and `keys = "Power"` (see [controls](controls.md#custom-keys)).

## Idle

In minutes. 0, the default, is never.

```toml
lock-after = 5
screen-off-after = 5    # does not lock
sleep-after = 15        # locks first
```

- Also applies while charging.
- Video playback prevents all three if the app requests it.
- Do not combine with the idle settings of a shell or `swayidle`.

## Power profiles

Power saver, Balanced and Performance require power-profiles-daemon or TuneD. Change them in Settings > **Power** or
the [control panel](control-panel.md).
