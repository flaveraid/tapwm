# App permissions

`tapwm` uses `security-context` to block privileged Wayland protocols from sandboxed Flatpak apps. Unsandboxed programs keep full compositor access.

> **Warning:** No security expert has reviewed this implementation. **Do not rely on it for high-stakes isolation.**

| Capability | Flatpak (sandboxed) | Unsandboxed programs |
|---|---|---|
| Show its own windows and receive input for them | Yes | Yes |
| Receive `tapwm` [shortcuts](controls.md#apps-that-take-shortcuts) while focused | Yes | Yes |
| Copy, and paste into the focused window | Yes | Yes |
| Read or change clipboard in the background | No | Yes |
| Screenshots or screen recording | Via [portal](programs.md#file-pickers-dark-mode-and-screen-sharing) | Yes |
| Type or send shortcuts | No | Yes |
| Act as an input method | No | Yes |
| List, switch, or close other windows | No | Yes |
| Draw screen overlays or panels | No | Yes |
| Lock or unlock the screen | No | Yes |
| Turn screens off or change display mode, position, scale, rotation, or colors | No | Yes |
| Create nested sandboxes (`security-context`) | No | Yes |

A sandboxed app that requests a blocked protocol is disconnected.

## Verify a Flatpak is sandboxed

Requires Flatpak 1.15.6 or newer built with `security-context` support. Launch an app, then check the [log](troubleshooting.md#logs):

```sh
grep -a "starts in a sandbox" ~/.local/state/tapwm/tapwm.log
```

> **Warning:** If the app does not appear in that output, it has the **same access as any unsandboxed program**. Logging requires starting `tapwm` from the login screen.

## Not protected

- **Installed programs:** Can modify your files or replace `tapwm` and the lock screen.
- **X11 apps:** Can read each other's input and window contents (including Flatpak apps granted X11 access). They cannot inspect Wayland windows.
- **Home folder access:** Flatpak apps with home access can read your settings. Check with `flatpak info --show-permissions org.mozilla.firefox`.
- **Bugs:** Vulnerabilities in `tapwm`, Flatpak, portals, or the kernel.

## Other users

Other local users cannot connect while only you can access `XDG_RUNTIME_DIR` (standard with `logind` and `elogind`). `tapwm` disables X11 apps and logs why if `/tmp/.X11-unix` is writable by other users without the sticky bit.
