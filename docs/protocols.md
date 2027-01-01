# Wayland protocols

Apps and desktop tools only work with `tapwm` if it offers the Wayland protocols they need. This page lists the ones it offers, and the ones on the roadmap.

To see what your own session offers, install `wayland-utils` and run this inside `tapwm`:

```sh
wayland-info | grep interface
```

## Implemented

**Version** is the highest version of the protocol's main interface that `tapwm` offers. **Flatpak** says whether [sandboxed apps](app-permissions.md) can use it.

### Apps

| Purpose | Protocol | Version | Flatpak |
|---|---|---|---|
| Surfaces | `wl_compositor` | 5 | Yes |
| Shared memory buffers | `wl_shm` | 2 | Yes |
| Touch, pointer, and keyboard | `wl_seat` | 9 | Yes |
| Screens | `wl_output` | 4 | Yes |
| Screen position and size | `xdg-output` | 3 | Yes |
| Windows and menus | `xdg-shell` | 6 | Yes |
| Window borders | `xdg-decoration` | 1 | Yes |
| Dialogs | `xdg-dialog` | 1 | Yes |
| Dialogs that belong to another app's window | `xdg-foreign-unstable-v1`, `xdg-foreign-unstable-v2` | 1 | Yes |
| Window icons | `xdg-toplevel-icon` | 1 | Yes |
| Bringing a window to the front | `xdg-activation` | 1 | Yes |
| Copy, paste, and drag and drop | `wl_data_device_manager` | 3 | Yes |
| Middle-click paste | `primary-selection` | 1 | Yes |
| Pen | `tablet-unstable-v2` | 1 | Yes |
| Touchpad gestures in apps | `pointer-gestures` | 3 | Yes |
| Mouse look in games and 3D apps | `relative-pointer-unstable-v1` | 1 | Yes |
| Locking the pointer, or keeping it inside a window | `pointer-constraints-unstable-v1` | 1 | Yes |
| Cursor shapes | `cursor-shape` | 2 | Yes |
| Text fields | `text-input-unstable-v3` | 2 | Yes |
| Keeping the screen on | `idle-inhibit` | 1 | Yes |
| Passing shortcuts to remote desktops and virtual machines | `keyboard-shortcuts-inhibit-unstable-v1` | 1 | Yes |

### Graphics

| Purpose | Protocol | Version | Flatpak |
|---|---|---|---|
| GPU buffers | `linux-dmabuf` | 5 | Yes |
| Explicit GPU sync | `linux-drm-syncobj` | 1 | Yes |
| Cropping and scaling | `viewporter` | 1 | Yes |
| Solid colors without a full-size buffer | `single-pixel-buffer` | 1 | Yes |
| Fading a surface without redrawing it | `alpha-modifier` | 1 | Yes |
| Fractional scaling | `fractional-scale` | 1 | Yes |
| Exact frame times for video players | `presentation-time` | 2 | Yes |
| Showing each queued frame for at least one refresh | `fifo` | 1 | Yes |
| Showing a frame no earlier than a set time | `commit-timing` | 1 | Yes |
| Saying that a surface shows photos, video, or a game | `content-type` | 1 | Yes |

### Shells and tools

| Purpose | Protocol | Version | Flatpak |
|---|---|---|---|
| Panels, launchers, wallpaper, keyboards | `wlr-layer-shell` | 4 | No |
| On-screen typing | `virtual-keyboard` | 1 | No |
| Input methods | `input-method-unstable-v2` | 1 | No |
| Switching and closing windows | `wlr-foreign-toplevel-management` | 3 | No |
| Window lists | `ext-foreign-toplevel-list` | 1 | No |
| Lock screen | `ext-session-lock` | 1 | No |
| Idle | `ext-idle-notify` | 2 | Yes |
| Screen off | `wlr-output-power-management` | 1 | No |
| Display settings | `wlr-output-management` | 3 | No |
| Night light | `wlr-gamma-control` | 1 | No |
| Screenshots and recording | `wlr-screencopy` | 3 | No |
| Screenshots and recording, including single windows | `ext-image-copy-capture`, `ext-image-capture-source` | 1 | No |
| Clipboard managers | `wlr-data-control` | 2 | No |
| Clipboard managers | `ext-data-control` | 1 | No |
| Sandboxes | `security-context` | 1 | No |
| `tap-shell` | [`tapwm-bar`](../protocols/tapwm-bar-v1.xml) | 1 | No |

> **Warning:** `tapwm-bar` is private and may change between `tapwm` versions. Do not build other programs on it.

An app can only hold the pointer while its window has the keyboard. Switching windows, opening the overview, or locking the screen always frees it. The same goes for [shortcuts](controls.md#apps-that-take-shortcuts).

With `fifo` and `commit-timing`, games and video players can hand over frames ahead of time. SDL3 apps need `fifo` to run without XWayland. Queued frames of a window that is off screen move on about once per second.

`tapwm` accepts `content-type` hints but does not act on them yet. They change nothing on screen.

`linux-drm-syncobj` is missing when `tapwm` runs nested in a window, or when the graphics driver does not support it. See [Known issues](known-issues.md#compositor).

## Roadmap

No dates. **Smithay** says where the server code would come from: the version `tapwm` uses, only Smithay's `master` branch, or nowhere yet, so `tapwm` would have to write it.

### Planned

| Protocol | What it is for | Smithay |
|---|---|---|
| `wlr-virtual-pointer` | Remote control and automation tools that move the pointer | `master` only |
| `xdg-toplevel-drag` | Dragging a browser tab out into its own window | No |
| `color-management` | HDR and wide-gamut color | No |

`wlr-virtual-pointer` lets a program click anywhere, so sandboxed apps will not get it.

### Considering

| Protocol | What it is for | Smithay |
|---|---|---|
| `xdg-system-bell` | Alert sounds from apps | Yes |
| `xdg-toplevel-tag` | Telling apart windows of the same app | Yes |

### Not planned

| Protocol | Why |
|---|---|
| `drm-lease` | Mainly for VR headsets |
