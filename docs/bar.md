# Bar

tap-shell is the touch shell of tapwm: this bar, [Home](home.md), the [control panel](control-panel.md),
[notifications](notifications.md) and the [tray](tray.md). It is optional and also runs on other
compositors with `wlr-layer-shell` v4, `wp-viewporter`, `wl-seat` v5, `wl-compositor` v4 (plus
`wlr-foreign-toplevel-management` or `ext-workspace`). Optional: `ext-background-effect` v1 (blur),
`text-input` v3, and `xdg-output`.

The bar is a map of the strip. Each item is a window; under tapwm, the last one is Home (on other compositors, it opens
search when `search = true`). The two windows of a split pair touch.

## Setup

1. Install it: [Fedora](install.md#fedora), or [from source](install.md#add-to-the-login-screen).
2. Add it to `~/.config/tapwm/config.toml`, then log out and in:

   ```toml
   startup = ["tap-shell"]
   ```

Compatibility uses `tapwm-bar-v1` (version 1). With [program limits](limits.md), tap-shell by default gets access only
when launched directly by tapwm (such as from `startup` or `-e`) from `/usr/bin` or `/usr/local/bin`; an entry in
`/etc/tapwm/programs.toml` overrides that.

If you also run a [desktop shell](programs.md#desktop-shells), turn off its bottom bar and its notifications.

## Gestures

| On the bar | Action |
|---|---|
| Tap an item | Go to that window |
| Flick left or right | Next or previous window (tapwm) |
| Slide left or right | Move along the strip (tapwm) |
| Hold | [Previews](#previews) (tapwm) |
| Swipe up | Launcher (configured by tapwm's bottom-edge gesture) |
| Two-finger swipe up | [On-screen keyboard](on-screen-keyboard.md) (configured by tapwm's bottom-edge gesture) |

Taps, holds, and horizontal slides go straight to the bar with no delay. Under tapwm, swipe-up, region swipes and
two-finger region pinches, and three- or four-finger gestures starting on the bar use
[tapwm's gesture settings](controls.md#custom-gestures). On other compositors, swipe-up gestures are off.

## Previews

Under tapwm, hold the bar or hold three fingers anywhere. Slide to a window and lift, or lift and tap one. The search
field above finds [apps and windows](home.md#search). The button with three dots opens the [tray menu](tray.md) of the
app.

To change the three-finger hold, use [Settings](settings-app.md) > **Gestures** > **Hold**.

## Desktop layout

Active while a keyboard is attached. Items show window names, and the time and battery are at the right end.

| Mouse | Action |
|---|---|
| Point at an item | Preview (tapwm) |
| Scroll | Move between windows (tapwm) |
| Right-click an item | Window and [tray menu](tray.md) (no **Pin pair to Home** outside tapwm) |
| Click the time | [Control panel](control-panel.md) |

## Shortcuts

Under tapwm, the left end has Ctrl+C, Ctrl+V and Ctrl+Z. A tap sends the keys to the active app. In terminals, copy and
paste send Ctrl+Shift+C and Ctrl+Shift+V. Shortcuts that the app does not have are faint.

Change them in [Settings](settings-app.md) > **Shortcuts**, or in `~/.config/tap-shell/config.toml`:

```toml
shortcuts = ["Copy", "Paste", "Select all", "Esc", "Ctrl+Shift+T"]
```

Keys of named shortcuts, also for terminals and single apps, are [set in tapwm](controls.md#send-shortcuts).

## Progress

Items fill as their app reports progress. Stripes mean that the amount is unknown. A dot marks work that finished in
another window. To turn this off: `progress = false`.

### Terminals

`tap-progress` passes on the progress of programs in any terminal.

For one command:

```sh
tap-progress make
```

For every program, set it as the terminal's shell. It starts the shell in `$SHELL`.

foot, in `~/.config/foot/foot.ini`, above the first section:

```ini
shell=tap-progress
```

Alacritty 0.14 or newer, in `~/.config/alacritty/alacritty.toml`:

```toml
[terminal]
shell = "tap-progress"
```

Test it in a new window:

```sh
for i in $(seq 0 5 100); do printf '\033]9;4;1;%s\033\\' $i; sleep 0.2; done; printf '\033]9;4;0\033\\'
```

Programs report progress with the sequence OSC 9;4. Older versions of cargo need this in `~/.cargo/config.toml`:

```toml
[term.progress]
term-integration = true
```

### Apps

Apps that send the Unity `LauncherEntry` signal are supported.

## Settings

[Settings](settings-app.md) > **Bar and notifications**, or `~/.config/tap-shell/config.toml`:

| Setting | Default | |
|---|---|---|
| `start-anywhere` | `true` | Start slides anywhere on the bottom edge |
| `short-slides` | `true` | About 9 mm per window, instead of the width of an item |
| `mode` | `"auto"` | `"tablet"` or `"desktop"` to fix the layout |
| `icons` | `"color"` | `"themed"` for the colors of the bar |
| `icon-theme` | `""` | Icon theme name (empty: system default) |
| `blur` | `false` | Blur behind the bar and the control panel (requires `ext-background-effect` v1); uses more graphics power |
| `shortcut-labels` | `"keys"` | `"keys"`, `"names"`, or `"icons"` (falls back when crowded) |
| `desktop-shortcuts` | `true` | Show shortcuts in the desktop layout |
| `clock`, `tablet-clock` | `true`, `false` | Time and battery in the desktop and tablet layouts |
| `hours` | `"auto"` | `"12"`, `"24"`, or `"auto"` |
| `keyboard-button` | `true` | Button for the on-screen keyboard (tapwm, with `on-screen-keyboard` set) |
| `wallpaper` | `""` | Picture behind windows when the compositor does not hand one off |

Under tapwm, tap-shell also draws the [wallpaper](themes.md#wallpaper) by default (`wallpaper-program = "bar"`).
`tap-shell --print-config` lists all settings. Colors can [follow the wallpaper](themes.md).
