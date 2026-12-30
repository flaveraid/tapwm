# Home

Home comes after the last window. Requires [tap-shell](bar.md).

Home shows a search bar, pinned apps, and a grid of installed apps.

| Action | Result |
|---|---|
| Tap an app | Start it |
| Hold an app, or right-click it | Open a menu to pin or unpin it |
| Drag or scroll | Scroll the app grid |
| Type on a keyboard | [Search](#search) |
| Swipe sideways | Back to the windows |

## Search

On Home and above the [previews](bar.md#previews). Finds apps by name and keyword, and open windows by title. Return opens the first match.

To use it for Super+D and the launcher gestures too, set this in `~/.config/tapwm/config.toml`:

```toml
launcher = "bar"
```

## Settings

In `~/.config/tap-shell/config.toml`:

| Setting | Default | |
|---|---|---|
| `search` | `true` | `false` leaves Home empty and uses the launcher of tapwm |
| `terminal` | `"foot"` | For apps that run in a terminal |

Pins are in `tap-shell/pinned.toml` and recent apps in `recent-apps` next to it, under `$XDG_STATE_HOME` (default: `~/.local/state`).
