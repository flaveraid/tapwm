# Home

Home comes after the last window. Requires [tap-shell](bar.md) running under tapwm.

Home uses a responsive 12-column widget grid. The default layout includes **Clock**, **Weather**, **Search**, **Settings**, **Edit**, **Pinned** apps, **All apps**, **Recents**, and the **Fan** pad.

| Action | Result |
|---|---|
| Tap an app | Start it |
| Hold an app and let go, or right-click it | Menu to pin, unpin, swap/separate pairs, or manage groups |
| Hold an app and drag it | Pin, reorder, group, or unpin by dragging away from Pinned |
| Tap **Edit** (or right-click empty space -> **Edit Home**) | Enter Edit mode to rearrange widgets |
| Tap **Weather** | Refresh weather |
| Type on a keyboard | [Search](#search) |
| Swipe sideways | Back to the windows |

## Widgets and Edit mode

In Edit mode:

- Drag a widget to move it across the 12-column grid (colliding widgets shift down, or same-size widgets swap).
- Drag the bottom-right handle to resize a widget's column and row spans.
- Use the **Icons / List** toggle badge on an Apps container (or tap the widget for options) to switch between icon grid view and list view, or change its source.
- Tap **×** to remove a widget, **+ Add widget** to add one, **Reset** to restore the default layout, or **Done** (or **Escape**) to exit.

Available widgets:

- **Clock**, **Weather**, **Search**, **Fan** (at most one of each)
- **Apps** containers: **Pinned**, **All apps**, **Categories**, **Recents**, or any single category (at most one container per source; each can display in **Icons** or **List** view)
- **Buttons**: **Settings**, **Controls**, **Power**, **Lock**, **Keyboard**, **Rotate**, **Browser**, **Edit**, or custom shell commands in `home.toml`

## Groups and pairs

Drag an app onto a pinned app:

- **Group** (upper half): one pin for several apps. Tap its name to rename it.
- **Pair** (lower half): opens both apps in [split view](windows.md#split-view). Open windows are reused.

To pin an open pair, use **Pin pair** in the [overview](overview.md#buttons), or **Pin pair to Home** in the menu of a window on the bar (tapwm). **Pin category** in a Categories or single-category container pins all its apps, including ones installed later.

In **All apps**, drag an app onto another ungrouped app to create a custom group, or onto an existing group to add it. Tap a group to open it, tap its name to rename it, and hold/right-click a member to remove it or the group to ungroup it.

## Fan

Opens an app in one movement:

1. Press the Fan pad. Categories appear around the finger.
2. Slide to a category, then to an app.
3. Lift.

Slide back to the start for another category. Lift anywhere else to cancel.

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
| `search` | `true` | `false` leaves Home empty and uses the launcher of tapwm (no effect outside tapwm) |
| `terminal` | `"foot"` | For apps that run in a terminal |
| `weather-location` | `""` | Empty for automatic IP lookup, `"lat,lon"`, or a city name |
| `weather-unit` | `"auto"` | `"auto"`, `"c"`, or `"f"` (uses Open-Meteo via `curl`) |

Pins are in `tap-shell/pinned.toml`, widget layout and All apps groups in `tap-shell/home.toml`, and recent apps in `recent-apps` next to them, under `$XDG_STATE_HOME` (default: `~/.local/state`).
