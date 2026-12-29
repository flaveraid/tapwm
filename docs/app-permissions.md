# App permissions

tapwm keeps privileged features from sandboxed apps. No security expert has reviewed it. **Do not rely on it for
anything important.**

| | Flatpak | Other programs, without [limits](limits.md) |
|---|---|---|
| Show windows, and get touches and keys meant for them | Yes | Yes |
| Copy, and paste into its active window | Yes | Yes |
| Read or change the clipboard in the background | No | Yes |
| Take screenshots or record the screen | Through a [portal](programs.md#file-pickers-dark-mode-and-screen-sharing) | Yes |
| Type or press shortcuts | No | Yes |
| Act as an input method, which sees what you type | No | Yes |
| List, switch and close other windows or workspaces | No | Yes |
| Draw over everything, like a panel | No | Yes |
| Lock and unlock the screen | No | Yes |
| Turn off the screen, or change its scale, rotation or colors | No | Yes |
| Create nested sandboxes (`security-context`) | No | Yes |

A sandboxed app that asks for a feature marked "No" is disconnected.

## Check your Flatpak

Requires Flatpak 1.15.6 or newer, built with security-context support. Open a Flatpak app, then run:

```sh
grep -a "starts in a sandbox" ~/.local/state/tapwm/tapwm.log
```

If the app is not listed, **it has the same access as any other program**. The log requires a start from the login
screen.

## Not protected

- **Installed programs:** can read and change your files, and replace the lock screen or tapwm. [Limits](limits.md)
  make this harder, not impossible.
- **X11 apps:** can see each other's input and contents, including Flatpak apps with X11 permission. They cannot see
  Wayland windows.
- **Flatpak permissions:** access to the home folder includes your settings. Check with
  `flatpak info --show-permissions APP`.
- **Bugs** in tapwm, Flatpak, the portals or the system.

## Other users

Other users cannot connect to tapwm if only you can open `XDG_RUNTIME_DIR`, as set up by logind and elogind. X11 apps
are turned off if other users could change `/tmp/.X11-unix` (unless owned by root or you with the sticky bit set); the
log says so.
