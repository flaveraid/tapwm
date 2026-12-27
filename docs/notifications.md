# Notifications

Notifications appear at the [bar](bar.md) item of their window for 8 seconds. Requires tap-shell.

| Action | Result |
|---|---|
| Tap | Go to the window |
| Push aside, or right-click | Dismiss |

Missed ones stay in the [control panel](control-panel.md) until tap-shell ends, and their window keeps a dot.

**Do not disturb** in the control panel sends new ones straight to the list, except critical ones. It turns off when
tap-shell restarts.

## With another shell

Only one program can show notifications. tap-shell waits 5 seconds at startup and lets another one go first. To use
tap-shell's, turn them off in the other shell. To turn off tap-shell's:

```toml
notifications = false
```
