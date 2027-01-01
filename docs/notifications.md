# Notifications

`tap-shell` shows desktop notifications next to their window's [bar](bar.md) item, or above the clock (centered when no window matches). Popups stay visible for 8 seconds by default. App-requested timeouts are clamped to 3–20 seconds, critical alerts stay until you dismiss them, and hovering or holding pauses the timer.

```toml
# ~/.config/tap-shell/config.toml
notifications = false   # let another daemon (e.g. mako) own notifications
```

| Action | Result |
|---|---|
| Tap | Focus the window and run the default action (if any) |
| Tap a button | Run that notification action |
| Swipe aside or right-click | Dismiss |

Missed notifications (up to 50, excluding transient ones) stay in the [control panel](control-panel.md) until `tap-shell` exits, and their bar item keeps a dot until you visit the window.

**Do not disturb** in the control panel routes new non-critical notifications straight to the list. It resets when `tap-shell` restarts.

## Using another daemon

Only one program can own notifications on D-Bus. `tap-shell` waits 5 seconds at startup so another daemon can claim the name first; set `notifications = false` to disable `tap-shell`'s handler outright.
