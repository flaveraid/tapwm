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

## Stutter

To see which frames miss a refresh, run with debug logging and swipe between windows. A late frame gets an `a frame showed late` line.

```sh
TAPWM_LOG=warn,tapwm=debug tapwm -e foot 2> tapwm.log
grep -E "drew a frame|showed late" tapwm.log
```

Every frame also gets a `drew a frame` line:

| Field | Meaning |
|---|---|
| `since_refresh` | Time from the last refresh until drawing started. Long after the screen was still |
| `took` | Time spent drawing |
| `is_queued` | `false` if nothing on screen changed |
| `late` | How long after its refresh a late frame showed |

| What you see | Likely cause |
|---|---|
| Late frames, short `took`, in any animation | Overlay planes or a busy GPU |
| Late frames only while one app draws | An app whose buffers are not ready in time |
| Late frames, long `took` | Drawing itself is slow |
| No late frames, but `since_refresh` varies | Animations are timed by drawing, not by display |

> **Warning:** Ignore a single late frame right after the screen was still. It may have been drawn just before a refresh, with no time to make it.
