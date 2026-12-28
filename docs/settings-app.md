# Settings app

tap-settings changes the settings of tapwm, tap-shell and tapboard. Open **tapwm Settings** from the launcher, or run
`tap-settings`. To open a page directly, add its name, such as `tap-settings gestures` (`--help` lists them).

| Section | Page | Contents |
|---|---|---|
| | Wallpaper and colors | Wallpaper, its folder and program, [colors from it](themes.md), dark or light |
| Compositor | Gestures | [Gestures](controls.md) and their actions |
| | Gesture regions | [Regions](controls.md#gesture-regions) and their gestures |
| | Keyboard shortcuts | [Keys](controls.md#custom-keys), actions, commands, lock-screen toggle |
| | Windows | [Split view](windows.md#split-view), [overview](overview.md), always-floating apps |
| | Animations | Speed and styles |
| | Display | [Rotation, scale, monitors, show touches](displays.md) |
| | Touchpad | Tapping, scrolling, speeds |
| | Power | [Power button, idle, power profile](power.md) |
| | Programs | Terminal, launcher, startup programs |
| Shell | Bar and notifications | [Bar](bar.md), [notifications](notifications.md), [tray](tray.md) |
| | Shortcuts | [Shortcuts on the bar](bar.md#shortcuts), keys for terminals and single apps |
| On-screen keyboard | Typing | [When it shows](on-screen-keyboard.md#when-it-shows), held keys, suggestions |
| | Size and theme | Height, margins, split keyboard, style |
| | Languages | Layouts |
| Lock screen | Locking | When to lock, lock program |

- **Changed settings** have a line at the left. The arrow resets one; **Reset page to defaults** resets the page.
- **Faded settings** cannot be used. The reason is shown below them.
- **Search** finds settings, gestures and related words. Return opens the first result.
- **Gesture regions:** drag a region to move it, or an edge or corner to resize it. **Remove region** also removes its
  gestures.
- **Shortcuts:** drag the handle to reorder. **Custom keys…** sets any keys.

## Files

The app edits the same [files](config-files.md) as you, only the lines that change. Comments stay. It does not touch
files with errors.

Only in the files:

| File | Settings |
|---|---|
| `tapwm/config.toml` | On-screen keyboard program, keyboard attach and detach commands, ignored keyboards, X11 program, event command, single colors, overview icon theme, `animations.*.enabled`, duration and curve of animations |
| `tap-shell/config.toml` | Custom `terminal` command, icon theme, single colors |
| `tapboard/config.toml` | Active layout (`layout-in-use`), key positions, held characters, single colors |
