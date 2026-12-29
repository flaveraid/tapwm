# Notifications

Notifications appear at the [bar](bar.md) item of their window (or above the clock / centered if none matches) for 8
seconds by default (app timeouts are clamped to 3–20 seconds; critical ones stay, and hovering or holding pauses the
timer). Requires tap-shell.

| Action | Result |
|---|---|
| Tap | Go to the window (and run the default action, if offered) |
| Tap a button | Run that notification action |
| Push aside, or right-click | Dismiss |

Missed ones (up to 50, excluding transient ones) stay in the [control panel](control-panel.md) until tap-shell ends;
their window keeps a dot until you visit it.

**Do not disturb** in the control panel sends new ones straight to the list, except critical ones. It turns off when
tap-shell restarts.

## With another shell

Only one program can show notifications. tap-shell waits 5 seconds at startup and lets another one go first. To use
tap-shell's, turn them off in the other shell. To turn off tap-shell's:

```toml
notifications = false
```
