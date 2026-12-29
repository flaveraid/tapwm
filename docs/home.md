# Home

Home comes after the last window. Requires [tap-shell](bar.md) running under tapwm.

- **Left:** pinned apps, then all apps, by name or by category.
- **Right:** recent apps without a window.
- **Bottom:** the [fan](#fan).

| Action | Result |
|---|---|
| Tap an app | Start it |
| Hold an app and let go, or right-click it | Menu to pin, unpin, swap/separate pairs, or manage groups |
| Hold an app and drag it | Pin, reorder, or unpin by dragging it away |
| Type on a keyboard | [Search](#search) |
| Swipe sideways | Back to the windows |

## Groups and pairs

Drag an app onto a pinned app:

- **Group** (upper half): one pin for several apps. Tap its name to rename it.
- **Pair** (lower half): opens both apps in [split view](windows.md#split-view). Open windows are reused.

To pin an open pair, use **Pin pair** in the [overview](overview.md#buttons), or **Pin pair to Home** in the menu of a
window on the bar (tapwm). **Pin category** in the category list pins all its apps, including ones installed later.

## Fan

Opens an app in one movement:

1. Press the bottom of Home. Categories appear around the finger.
2. Slide to a category, then to an app.
3. Lift.

Slide back to the start for another category. Lift anywhere else to cancel.

## Search

On Home and above the [previews](bar.md#previews). Finds apps by name and keyword, and open windows by title. Return
opens the first match.

To use it for Super+D and the launcher gestures too, set this in `~/.config/tapwm/config.toml`:

```toml
launcher = "bar"
```

## Settings

In `~/.config/tap-shell/config.toml`:

| Setting | Default | |
|---|---|---|
| `search` | `true` | `false` leaves Home empty and uses the launcher of tapwm (no effect outside tapwm) |
| `terminal` | `"foot"` | For apps that run in a terminal |

Pins are in `tap-shell/pinned.toml` and recent apps in `recent-apps` next to it, under `$XDG_STATE_HOME` (default:
`~/.local/state`).
