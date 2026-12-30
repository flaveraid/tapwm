# Known issues

tapwm is an early prototype. It is developed on one tablet, a Surface Pro 7+ with Fedora 45.

| Status | Meaning |
|---|---|
| Open | Does not work correctly |
| Not supported | Missing |
| Upstream | Depends on another project |
| Untested | Built, but not confirmed on real hardware or with real apps |

## Compositor

| Area | Issue | Status |
|---|---|---|
| Overview | Some apps have a generic icon or none | Upstream |
| Rotation | Without systemd, the sensor may only work with elogind | Upstream |
| Monitors | Choosing resolution and refresh rate | Not supported |
| Monitors | Changing the position from the display settings of a shell | Not supported |
| Monitors | Monitors on a second graphics card, as in some docks | Not supported |
| Monitors | Using a monitor with the cover closed, or turning off one screen | Not supported |
| Monitors | Touching a monitor with a touchscreen acts on the tablet | Open |
| Monitors | Two monitors of the same model can swap windows after unplugging | Open |
| Monitors | More than one monitor | Untested on hardware |
| Recording | Processor use | Measured in a virtual machine only |
| Night light | Does not work when tapwm runs in a window | Not supported |

## Shell

| Area | Issue | Status |
|---|---|---|
| Bar | Running next to a desktop shell | Untested on a tablet |
| Shortcuts | Terminals inside other apps, such as code editors, get the normal keys. Workaround: set keys for that app | Open |
| Shortcuts | Keys missing from the keyboard layout do nothing | Open |
| Search | File and web search, hiding apps, opening private windows | Not supported |
| Control panel | Microphones | Tested with simulated devices only |
| Control panel | Power profiles with TuneD | Untested |
| Notifications | Sounds, inline replies, grouping, buttons in the control panel | Not supported |
| Notifications | Everyday apps | Untested |
| Tray | Some apps are matched to the wrong window or to none | Open |
| Tray | Apps that signal only by changing their icon get no dot | Open |

## Keyboard

| Area | Issue | Status |
|---|---|---|
| On-screen keyboard | [Some apps](on-screen-keyboard.md#when-it-shows) do not report text fields | Upstream |
| On-screen keyboard | Autocorrect | Not supported |
| On-screen keyboard | Languages written from right to left | Not supported |
| On-screen keyboard | Layouts and words have not been checked by native speakers | Untested |
| On-screen keyboard | Some words are missing or odd, and some names lack a capital letter | Open |
| Suggestions | Terminals and X11 apps | Not supported |
| Suggestions | Firefox and Qt apps | Untested |
| Input methods | Anything other than pinyin with fcitx5 | Untested |

## Configuration

| Area | Issue | Status |
|---|---|---|
| Themes | tap-shell colors with Noctalia | Untested |
| Desktop shells | Features that Noctalia and Dux offer only for compositors they know | Upstream |
| Desktop shells | Noctalia on a tablet | Untested |

## Security

| Area | Issue | Status |
|---|---|---|
| App permissions | No review by a security expert | Open |
| App permissions | Flatpak in Alpine lacks security-context support (end of 2026) | Upstream |
| App permissions | X11 apps can [see each other's input](app-permissions.md#not-protected) | Upstream |

## Platform

| Area | Issue | Status |
|---|---|---|
| Login screen | Display managers other than GDM and SDDM | Untested |
| Fedora | Packages for other versions (spec targets `x86_64` and `aarch64`; Copr setup documents `x86_64`) | Not supported |
| Without systemd | Alpine and Void | Tested in a virtual machine only |
