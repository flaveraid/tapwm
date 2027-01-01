# Known issues and roadmap

`tapwm` is an early prototype developed on a Surface Pro 7+ running Fedora 45. Check this list before filing bugs or relying on a feature.

| Status | Meaning |
|---|---|
| Open | Broken or misbehaving |
| Not supported | Not built yet |
| Upstream | Depends on another project |
| Untested | Built, not verified on real hardware or apps |

## Compositor

| Area | Issue | Status |
|---|---|---|
| Overview, bar | Apps that neither install an icon nor send one (`xdg-toplevel-icon`) show a generic icon or none. X11 apps cannot send one | Upstream |
| Rotation | Without systemd, sensor may only work with `elogind` | Upstream |
| Monitors | Picking resolution and refresh rate (via `wlr-output-management`) | Untested |
| Monitors | Setting position from a shell's display settings (via `wlr-output-management`) | Untested |
| Monitors | Monitors on a second GPU (some docks) | Not supported |
| Monitors | Clamshell mode or turning off one screen (via `wlr-output-management`) | Untested |
| Monitors | Touches on an external touchscreen monitor register on the tablet's screen instead | Open |
| Monitors | If two identical monitors lack serial numbers and you swap their cables, their windows swap too | Open |
| Monitors | Multi-monitor setups | Untested on hardware |
| Video | Explicit GPU sync when running nested in a window | Not supported |
| Games | Mouse look when running nested in a window, as the host only reports where the pointer is | Not supported |
| Pen | Pressure curves and button remapping | Not supported |
| Recording | CPU usage | Measured in a VM only |
| Night light | Unavailable when running nested in a window | Not supported |

## Shell

| Area | Issue | Status |
|---|---|---|
| Shortcuts | Embedded terminals (such as inside code editors) receive regular shortcuts instead of terminal shortcuts; add a per-app override | Open |
| Shortcuts | Shortcuts using keys missing from the active keyboard layout do nothing | Open |
| Search | Searching files or the web, hiding apps from Home, and launching private browser windows | Not supported |
| Control panel | Joining new Wi-Fi networks | Not supported |
| Control panel | Wi-Fi without NetworkManager (e.g. `iwd` only) | Not supported |
| Control panel | Pairing Bluetooth devices | Not supported |
| Control panel | Bluetooth toggle | Tested with simulated BlueZ only |
| Control panel | Microphones | Tested with simulated devices only |
| Notifications | Sounds, inline replies, grouping, and action buttons inside the panel list | Not supported |
| Notifications | Behavior with everyday desktop apps | Untested |

## Keyboard

| Area | Issue | Status |
|---|---|---|
| On-screen keyboard | [Some apps](on-screen-keyboard.md#when-it-shows) do not report text fields | Upstream |
| On-screen keyboard | Autocorrect | Not supported |
| On-screen keyboard | Right-to-left languages | Not supported |
| On-screen keyboard | Non-English layouts | Untested by native speakers |
| Shortcuts | X11 apps cannot [take shortcuts](controls.md#apps-that-take-shortcuts), as `xwayland-satellite` does not pass that on | Upstream |
| Input methods | Input methods other than `fcitx5` pinyin | Untested |

## Security

| Area | Issue | Status |
|---|---|---|
| App permissions | No review by a security expert | Open |
| App permissions | Flatpak in Alpine lacks `security-context` support (late 2026) | Upstream |
| App permissions | X11 apps can [see each other's input](app-permissions.md#not-protected) | Upstream |

## Platform

| Area | Issue | Status |
|---|---|---|
| Login screen | Display managers other than GDM and SDDM | Untested |
| Fedora | Releases other than Fedora 45 (spec targets `x86_64`/`aarch64`; Copr guide uses `x86_64`) | Not supported |
| Without systemd | Alpine and Void | Tested in a VM only |

## Roadmap

No dates. Wayland protocols have [their own roadmap](protocols.md#roadmap).

**Planned:**

- **Bar:** Drag an app onto the screen to pair it with the current window.

**Considering:**

- **On-screen keyboard:** Swipe typing.
- **Security:** Administrator password prompts (`polkit`).
- **Platform:** Whether to support Linux phones.
