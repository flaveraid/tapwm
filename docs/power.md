# Power

`tapwm` controls the power button and idle timeouts for locking, turning off the screen, and sleeping. Sleep and power off require `systemd-logind` or `elogind`.

```toml
power-button = "sleep"
lock-after = 5          # minutes (0 = never, max 1440)
screen-off-after = 5    # does not lock
sleep-after = 15        # locks first
```

## Power button

| Value | Short press |
|---|---|
| `"sleep"` | Sleep (locks first if `lock-on-sleep = true`) |
| `"power-menu"` | Open `tap-shell`'s [power menu](control-panel.md#power-menu), or sleep if `tap-shell` is not running or the screen is locked |
| `"lock"` | Lock the screen |
| `"screen-off"` | Turn off the screen **without locking** |
| `"power-off"` | Power off immediately |
| `"nothing"` | Ignore |

> **Warning:** `"power-off"` shuts down immediately without confirmation. `"screen-off"` does **not** lock the screen.

- **Waking up:** When the screen is off, or within 2 seconds of waking from sleep, pressing the power button only turns the screen back on instead of running the action above.
- **Long presses:** Presses lasting 2 seconds or longer are ignored.
- **System override:** While `tapwm` runs, this overrides `HandlePowerKey` in `logind.conf`. With `seatd` alone, tools like `acpid` may also react.
- **Custom command:** Override with `[[key]]` and `keys = "Power"` ([custom keys](controls.md#custom-keys)).

## Idle

Timeouts are in minutes (up to 1440). `0` disables a timeout (the default), and `lock-on-sleep` defaults to `true`.

- **On power:** Timeouts still apply while charging.
- **Video playback:** Apps that inhibit idle prevent all three timeouts while unlocked and visible.

> **Warning:** Do not combine these timeouts with `swayidle` or another shell's idle settings.

## Power profiles

Power saver, Balanced, and Performance require `power-profiles-daemon` or `TuneD`. Switch them from the [control panel](control-panel.md).
