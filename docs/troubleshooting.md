# Troubleshooting

See also [Known issues](known-issues.md).

| Problem | Solution |
|---|---|
| Empty screen after login | Super+Return opens a terminal. Run `tapwm --check-config`, then look for the names of your `startup` programs in the log |
| A setting has no effect | `tapwm --check-config` |
| A program quits | Look for "Disconnected a program" in the log |
| A program lacks access | Look for "Limits:" in the log. See [Program limits](limits.md) |
| Something is slow | [Profiling](profiling.md) |
| A window floats, or does not | [Floating windows](windows.md#floating-windows) |
| Colors do not follow the wallpaper | [Themes](themes.md#no-colors) |
| The lock screen rejects your password | [Lock screen](lock-screen.md#before-you-rely-on-it) |
| The on-screen keyboard does not appear | [When it shows](on-screen-keyboard.md#when-it-shows) |

## Logs

Started from the login screen: `~/.local/state/tapwm/tapwm.log`. The previous log is `tapwm.log.old`.

Otherwise:

```sh
TAPWM_LOG=debug ./target/release/tapwm -e foot 2> tapwm.log
```

## Events

Show gestures and keyboard changes as notifications (requires `mako` and `notify-send`):

```toml
startup = ["mako"]
event-command = 'notify-send -t 3000 tapwm "$TAPWM_EVENT"'
```
