# What apps may do

Panels, lock screens, clipboard managers and on-screen keyboards need more access than
ordinary apps should have. tapwm tries to keep that access from apps that run in a sandbox.
This is a small part of keeping a computer safe, and most of the work is done by Flatpak and
the portals.

tapwm is a young prototype. No security expert has reviewed it, and this part has only been
tried with a small test app and on one tablet. Please do not rely on it for anything
important, and report what you find.

## Who gets what

| | Sandboxed app (Flatpak) | Any other program, without [limits](limits.md) |
|---|---|---|
| Show windows, and get touches and keys meant for them | Yes | Yes |
| Copy, and paste into its own window while you use it | Yes | Yes |
| Read or change the clipboard in the background | No | Yes |
| Take screenshots or record the screen | Through a portal | Yes |
| Type or press shortcuts for you | No | Yes |
| Act as an input method, which sees what you type | No | Yes |
| List, switch and close the windows of other apps | No | Yes |
| Draw over everything, like a panel | No | Yes |
| Lock the screen, and unlock it again | No | Yes |
| Turn off the screen, or change its scale, rotation or colors | No | Yes |

The features with a "No" are not offered to a sandboxed app, and asking anyway ends its
connection. For screenshots, screen sharing and files it asks
[a portal](programs.md#file-pickers-dark-mode-and-screen-sharing), which decides whether to ask you.

## How tapwm tells them apart

Flatpak itself marks the connection of each app it starts (the security-context protocol), and the app should not be able to remove it. This needs Flatpak
1.15.6 or newer, built with support for it, which is up to your distribution: at the end of
2026, the package in Void had it and the one in Alpine did not. To check yours, open a
Flatpak app and look for its name in the log:

```sh
grep -a "starts in a sandbox" ~/.local/state/tapwm/tapwm.log
```

If nothing is there, tapwm treats Flatpak apps like any other program. The log is only
written when tapwm starts from the login screen.

## What this does not protect against

As far as we know:

- Programs that you install normally. They can read and change your files, and so could
  replace your lock screen or tapwm itself. The [limits](limits.md) make
  some things harder for them, but would not stop a determined one. A Flatpak is the safer choice for what you do not fully trust, but no guarantee.
- X11 apps from each other. They all share one X server, where each can see what you type
  into the others and what they show. That includes a Flatpak app with permission to use
  X11. It cannot see Wayland windows this way.
- Permissions that you give a Flatpak app. With access to your home folder, for example,
  it can change your settings. `flatpak info --show-permissions APP` lists them.
- Mistakes in tapwm, Flatpak, the portals or the system below them.

## Locking and other users

**While the screen is locked**, tapwm sends keys to the lock screen only, past any input
method. If tapwm crashes then, it is meant to [end your login](lock-screen.md#if-something-crashes).

**Other users of the same computer** should not be able to connect to tapwm, as long
as only you can open `XDG_RUNTIME_DIR`, which is how logind and elogind set it up. X11 apps
are turned off if `/tmp/.X11-unix` belongs to another user or if others may change what is
in it, because they could then pose as the X server. The log says so when that happens.
