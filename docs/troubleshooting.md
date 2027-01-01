# Troubleshooting

Start by checking your config syntax and reading the compositor log. Most startup and silent-failure issues show up in one of those two places.

```sh
tapwm --check-config
```

| Problem | What to check |
|---|---|
| Empty screen after login | Press `Super+Return` for a terminal, run `tapwm --check-config`, then check `startup` entries in the log |
| A setting does nothing | Run `tapwm --check-config` |
| An app closed unexpectedly | Search the log for `Disconnected a program` |
| Window floats or won't float | [Floating windows](windows.md#floating-windows) |
| Colors don't follow wallpaper | [Colors not updating](themes.md#colors-not-updating) |
| Touchpad stops while you hold keys in a game | Set `disable-while-typing = false` under `[touchpad]` in `~/.config/tapwm/config.toml` |
| Shortcuts stop working in one app | The app [has them](controls.md#apps-that-take-shortcuts). Press `Super+Escape` to take them back |
| On-screen keyboard won't show | [When it shows](on-screen-keyboard.md#when-it-shows) |

## Logs

When launched from the login screen, logs go to `~/.local/state/tapwm/tapwm.log` (the previous run is `tapwm.log.old`). For manual runs, capture debug output directly:

```sh
TAPWM_LOG=debug ./target/release/tapwm -e foot 2> tapwm.log
```

## Events

To inspect gestures and keyboard state changes as notifications (requires `mako` and `notify-send`):

```toml
startup = ["mako"]
event-command = 'notify-send -t 3000 tapwm "$TAPWM_EVENT"'
```
