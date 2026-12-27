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
| Gestures | Label of a sent shortcut | Untested on a tablet |
| Windows | Vertical split in portrait mode | Untested on a tablet |
| Windows | Fix for windows that return to the front, as with the Proxmox console in Firefox | Untested with Proxmox |
| Picture-in-picture | Chromium 159 and mpv open a normal window | Upstream |
| Overview | Some apps have a generic icon or none | Upstream |
| Overview | Battery cost of the wallpaper blur | Not measured |
| Rotation | Without systemd, the sensor may only work with elogind | Upstream |
| Monitors | Choosing resolution and refresh rate | Not supported |
| Monitors | Changing the position from the display settings of a shell | Not supported |
| Monitors | Monitors on a second graphics card, as in some docks | Not supported |
| Monitors | Using a monitor with the cover closed, or turning off one screen | Not supported |
| Monitors | Touching a monitor with a touchscreen acts on the tablet | Open |
| Monitors | Two monitors of the same model can swap windows after unplugging | Open |
| Monitors | More than one monitor | Untested on hardware |
| Power | Power button | Untested on a tablet |
| Wallpaper | Moving wallpaper with a desktop shell, or programs other than `swaybg` | Untested |
| Recording | Processor use | Measured in a virtual machine only |
| Profiling | Times of the graphics chip and frames | Tested in a virtual machine only |
| Night light | Does not work when tapwm runs in a window | Not supported |

## Shell

| Area | Issue | Status |
|---|---|---|
| Bar | Running next to a desktop shell | Untested on a tablet |
| Bar | Battery cost of the background blur | Not measured |
| Shortcuts | Shortcuts on the bar | Untested on a tablet |
| Shortcuts | Terminals inside other apps, such as code editors, get the normal keys. Workaround: set keys for that app | Open |
| Shortcuts | Keys missing from the keyboard layout do nothing | Open |
| Progress | Most browser downloads. Firefox needs an add-on; Chrome reports only in KDE and Unity | Upstream |
| Progress | darktable, Shotcut and QGIS | Untested |
| Progress | Ctrl+Z after `tap-progress COMMAND` | Not supported |
| Progress | Programs inside tmux | Not supported |
| Progress | Progress can remain after an SSH command ends without reporting it | Open |
| Progress | Apps with several windows: shown on the one active at the start | Open |
| Home | Large categories: apps that do not fit are missing from the fan | Open |
| Search | File and web search, hiding apps, opening private windows | Not supported |
| Wi-Fi | Networks that need a personal certificate | Not supported |
| Wi-Fi | Hidden, hotel and work networks | Tested with simulated networks only |
| Wi-Fi | Sign-in pages are not announced while the panel is closed | Open |
| Bluetooth | Pairing started from the other device | Not supported |
| Bluetooth | Devices without a name are not listed | Open |
| Bluetooth | A device in use elsewhere is only shown as probable | Upstream |
| Mobile data | eSIM download, PUK, text messages | Not supported |
| Control panel | Mobile data, airplane mode, power menu, brightness of monitors, choosing audio devices | Tested with simulated devices only |
| Control panel | Power profiles with TuneD, or on a tablet | Untested |
| Notifications | Sounds, inline replies, grouping, buttons in the control panel | Not supported |
| Notifications | Everyday apps | Untested |
| Tray | Menus of X11 apps do not always close on an outside tap | Open |
| Tray | Menus of X11 apps open at the bottom or in the middle of the screen | Open |
| Tray | Messages of X11 tray icons | Not supported |
| Tray | X11 icons with Wine, or on a tablet | Untested |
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

## Lock screen

| Area | Issue | Status |
|---|---|---|
| tap-lock | PIN, fingerprint, face, second factor | Not supported |
| tap-lock | Accent keys that combine with a letter | Not supported |
| tap-lock | Notifications and media controls | Not supported |
| tap-lock | Unlocking on a tablet | Untested |

## Settings app

| Area | Issue | Status |
|---|---|---|
| Text fields | Pasting | Not supported |
| Accessibility | Screen readers | Not supported |
| Wallpaper | Choosing a file in another folder. Workaround: [config file](themes.md#wallpaper) | Not supported |
| Availability | An installed tap-shell that is not running is not detected | Open |

## Configuration

| Area | Issue | Status |
|---|---|---|
| Themes | tap-shell colors with Noctalia | Untested |
| Desktop shells | Features that Noctalia and Dux offer only for compositors they know | Upstream |
| Desktop shells | Background blur in Dux | Untested |
| Desktop shells | Noctalia on a tablet | Untested |

## Security

| Area | Issue | Status |
|---|---|---|
| App permissions | No review by a security expert | Open |
| App permissions | Flatpak in Alpine lacks security-context support (end of 2026) | Upstream |
| App permissions | X11 apps can [see each other's input](app-permissions.md#not-protected) | Upstream |
| Program limits | Noctalia | Untested |

## Platform

| Area | Issue | Status |
|---|---|---|
| Login screen | Display managers other than GDM and SDDM | Untested |
| Fedora | Packages for other versions and for ARM | Not supported |
| Without systemd | Alpine and Void | Tested in a virtual machine only |
