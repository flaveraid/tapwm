# Home

Home sits after the last window on the strip and shows a search bar, pinned apps, and all installed apps. It requires [`tap-shell`](bar.md).

```toml
# ~/.config/tapwm/config.toml
launcher = "bar"
```

| Action | Result |
|---|---|
| Tap an app | Launch it |
| Hold an app, or right-click it | Open a menu to pin or unpin it |
| Drag or scroll | Scroll the app grid |
| Type on a keyboard | [Search](#search) |
| Swipe sideways | Return to the windows |

## Search

Available on Home and above the [previews](bar.md#previews). It matches app names, keywords, and open window titles; press `Return` to open the top result.

Set `launcher = "bar"` in `~/.config/tapwm/config.toml` to route `Super+D` and launcher gestures here too.

## Settings

In `~/.config/tap-shell/config.toml`:

| Setting | Default | Notes |
|---|---|---|
| `search` | `true` | `false` leaves Home empty and uses `tapwm`'s launcher |
| `terminal` | `"foot"` | Terminal used for apps that run in a terminal |

Pinned apps live in `tap-shell/pinned.toml` and recent apps in `recent-apps` under `$XDG_STATE_HOME` (default: `~/.local/state`).
