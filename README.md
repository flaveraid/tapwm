# tapwm

A touch-first scrolling Wayland compositor for Linux tablets, written in Rust on
[Smithay](https://github.com/Smithay/smithay). It is an early prototype.

Each window fills the screen, and windows sit side by side on a strip. Swipe left
or right with three fingers to move along it, or up to put two of them side by side.
Dialogs and password prompts float over the window that they belong to.

## Build

Install Rust 1.87 or newer and the development libraries. On Fedora:

```sh
sudo dnf install cargo gcc pkgconf-pkg-config wayland-devel libinput-devel \
    libseat-devel systemd-devel mesa-libgbm-devel mesa-libEGL-devel \
    libxkbcommon-devel libdrm-devel pixman-devel foot fuzzel swaylock
```

`systemd-devel` is only there for `libudev`. tapwm does not need systemd; see
[Without systemd](#without-systemd) for Alpine and Void.

```sh
cargo build --release
```

This builds `target/release/tapwm` and `target/release/tapboard`, the on-screen keyboard.

## Try it on your desktop

Run it from a terminal and it opens as a window:

```sh
./target/release/tapwm -e foot -e foot
```

If the desktop has a touchscreen, touches inside the window should work, provided the
desktop does not claim three-finger swipes itself. Otherwise use the shortcuts.

## Run it on the tablet

By default no touch gesture quits tapwm, so attach the keyboard again for that.

1. Press Ctrl+Alt+F3 for a text console and log in.
2. Run `./target/release/tapwm -e foot -e foot`.
3. Press Super+Shift+E to quit.

Before you try the lock screen, see [Lock screen](#lock-screen).

This needs one of systemd-logind, elogind or seatd running. The Surface touchscreen
also needs the [linux-surface](https://github.com/linux-surface/linux-surface)
kernel.

If something goes wrong, run it with a log and look at `tapwm.log`:

```sh
TAPWM_LOG=debug ./target/release/tapwm -e foot 2> tapwm.log
```

If a program quits by itself, look for "Disconnected a program" in it: that is tapwm
cutting off a program, with the reason.

## Starting from the login screen

This puts tapwm in the list of sessions on the login screen. Run it again after each new
build:

```sh
sudo install -Dm755 target/release/tapwm target/release/tapboard assets/tapwm-session -t /usr/local/bin
sudo install -Dm644 assets/tapwm.desktop -t /usr/share/wayland-sessions
```

The log is in `~/.local/state/tapwm/tapwm.log` then, and that of the time before in
`tapwm.log.old`. This has been tried with GDM and SDDM.

## Without systemd

tapwm has been tried in a virtual machine on Alpine (OpenRC, musl, seatd) and on Void
(runit, glibc, elogind). For the touchscreen of a Surface you still need a kernel with
the linux-surface patches.

It needs three things that systemd would otherwise take care of:

- `udev`, to find the screen and input devices. eudev will do.
- `seatd` or `elogind`, to open them without being root.
- `XDG_RUNTIME_DIR`. elogind sets it when you log in. With seatd, do that yourself.

### Alpine

```sh
apk add cargo gcc musl-dev pkgconf wayland-dev libinput-dev libseat-dev eudev-dev \
    mesa-dev libxkbcommon-dev libdrm-dev pixman-dev \
    eudev udev-init-scripts-openrc seatd seatd-openrc dbus \
    mesa-dri-gallium mesa-egl mesa-gbm font-dejavu foot fuzzel swaylock
for service in udev udev-trigger udev-settle; do rc-update add $service sysinit; done
rc-update add udev-postmount default
rc-update add seatd default
adduser YOUR_NAME seat
```

Add this to `~/.profile`, then restart:

```sh
if [ -z "$XDG_RUNTIME_DIR" ]; then
    export XDG_RUNTIME_DIR=/tmp/runtime-$(id -u)
    mkdir -p -m 700 "$XDG_RUNTIME_DIR"
fi
```

### Void

```sh
xbps-install -S cargo gcc pkg-config wayland-devel libinput-devel libseat-devel \
    eudev-libudev-devel libgbm-devel MesaLib-devel libxkbcommon-devel libdrm-devel \
    pixman-devel eudev elogind dbus mesa-dri dejavu-fonts-ttf foot fuzzel swaylock
ln -s /etc/sv/dbus /etc/sv/elogind /var/service/
```

Log out and in again before you start tapwm.

On both, start it with `dbus-run-session -- ./target/release/tapwm` if you use programs
that need D-Bus, such as notifications.

## Controls

| Input | Action |
|---|---|
| Three-finger swipe left or right | Move between windows |
| Three-finger swipe down | Close the window |
| Three-finger swipe up | Put the window next to its neighbour, or back on its own |
| Drag the line between two windows, or its handle | Resize them |
| Swipe in from the left edge | Show all windows at once, or go back |
| Four-finger tap | Open a terminal (`foot`) |
| Four-finger swipe up | Open the launcher (`fuzzel`) |
| Four-finger swipe down from the top edge | Lock the screen (`swaylock`) |
| Swipe up from the bottom edge | Open the launcher (`fuzzel`) |
| Two-finger swipe up from the bottom edge | Show or hide the on-screen keyboard |
| Tap outside the launcher | Close the launcher |
| Any other one or two finger touch | Goes to the app |
| Super+Left, Super+Right | Move between windows |
| Super+Tab | Show all windows at once, or go back |
| Super+Return | Open a terminal |
| Super+D | Open the launcher |
| Super+S | Put two windows side by side, or undo it |
| Super+F | Let the window float, or put it on the strip |
| Super+K | Show or hide the on-screen keyboard |
| Super+R | Turn the screen by a quarter, and keep it that way |
| Super+Shift+R | Keep the screen as it is, or let it turn with the tablet again |
| Super+Q | Close the window |
| Super+L | Lock the screen |
| Super+Shift+E | Quit |
| Ctrl+Alt+F1 to F12 | Switch virtual terminal |

Three and four finger swipes work the same on a touchpad. Swipes from an edge need the
touchscreen, so with a touchpad use Super+Tab for the overview. A four-finger tap on a
touchpad has to last about a fifth of a second.

Move on past the last window for an empty screen. The next window opens there, and it goes away
when you move back.

In the overview of all windows, tap one to go to it, or swipe it up to close it. A tap
beside the windows, or another swipe from the left edge, goes back. The left and right
arrow keys choose a window, and Return or Escape goes to it.

The Super shortcuts also work on the on-screen keyboard: tap Super, then the other key.

When tapwm runs in a window, use Alt in place of Super. `tapwm --help` lists the
command-line options.

### Floating windows

A window floats in the middle of the screen, at its own size, if its app says one of these
about it:

- It belongs to another window, as most dialogs do, and file pickers that apps open through the
  [portal](#file-pickers-dark-mode-and-screen-sharing).
- It is a dialog that has to be answered first.
- It cannot be resized, like most password prompts.

All others go on the strip. tapwm does not look at titles, and has no list of apps.

A floating window stays with the window that it opened over: it moves along when you swipe,
and is there again when you come back. It keeps clear of the on-screen keyboard, and
shrinks if there is not enough room and its app allows that. Three fingers down close it, like
any other window.

Super+F changes a window by hand, and so does a gesture with the action `float`. If an app
says none of the above, you can have all its windows float with its app ID:

```toml
floating-apps = ["org.gnome.Calculator"]
```

For each new window, the log has the app ID, what the app said, and why the window floats. After
[starting from the login screen](#starting-from-the-login-screen), this shows it:

```sh
grep -a "New window\|Window changed" ~/.local/state/tapwm/tapwm.log
```

## Settings

Settings are in `~/.config/tapwm/config.toml`:

- gestures, and regions of the screen with gestures of their own
- whether the screen turns along with the tablet
- touchpad options, such as natural scrolling, tapping and speeds
- the width of the line between two windows
- apps whose windows always [float](#floating-windows)
- [animations](#animations)
- the [colors](#colors-from-the-wallpaper) of the line between windows and the like
- the terminal, launcher, lock screen and on-screen keyboard, and programs to start along with tapwm
- commands to run when the keyboard is attached or detached

Start from the defaults, which explain every setting:

```sh
mkdir -p ~/.config/tapwm
./target/release/tapwm --print-config > ~/.config/tapwm/config.toml
```

tapwm picks up changes when you save the file, except for `scale`, `startup`,
`ignore-keyboards` and `x11-command`, which need a restart. It skips entries with mistakes, and
`tapwm --check-config` explains what is wrong with them.

### Colors from the wallpaper

tapwm draws the line between windows with its handle, the frame in the overview and the
background without a wallpaper. Their colors are in the table `[colors]` of the settings file.

They can also follow the wallpaper, and so can the on-screen keyboard. Their colors then come
from `~/.config/tapwm/colors.toml` and `~/.config/tapboard/colors.toml`, which
[matugen](https://github.com/InioX/matugen) or a desktop shell writes from the templates in
`assets/matugen`. These go on top of the settings files, and changes show at once. Delete them to
go back.

For matugen and for Dux, which runs it, copy the templates:

```sh
mkdir -p ~/.config/matugen/templates ~/.config/tapwm ~/.config/tapboard
cp assets/matugen/*.toml ~/.config/matugen/templates/
```

Then add this to `~/.config/matugen/config.toml`. If that file is new, begin it with a line
`[config]`.

```toml
[templates.tapwm]
input_path = "~/.config/matugen/templates/tapwm.toml"
output_path = "~/.config/tapwm/colors.toml"

[templates.tapboard]
input_path = "~/.config/matugen/templates/tapboard.toml"
output_path = "~/.config/tapboard/colors.toml"
```

In Dux, change the wallpaper or the theme once to have it write the colors. With one of its own
themes instead of the wallpaper's colors, tapwm and the keyboard get the colors of that theme.

If the color files do not appear, run matugen by hand. This makes tapwm and the
keyboard blue until the next change of wallpaper, or says what is wrong:

```sh
matugen color hex "#3060c0" -m dark
```

- If a template "doesn't exist", copy the templates as above. While one is missing, Dux may fail to
  write any colors.
- If this works and Dux still does not write them, turn on "Run user templates" under "Matugen
  templates" in the theme settings of Dux.

Noctalia does not need matugen. Copy the templates to `~/.config/noctalia/templates/` and put the
same four settings, with that directory in `input_path`, in `~/.config/noctalia/templates.toml`.
The tables are called `[theme.templates.user.tapwm]` and `[theme.templates.user.tapboard]` there.

tapwm's colors are those of the style, dark or light, that the wallpaper program or shell is set
to. The keyboard gets both and switches with the desktop.

### Animations

Each of these can be turned off, or given another duration and curve:

| Table | What moves | Styles |
| --- | --- | --- |
| `slide` | Windows, after a swipe and when one opens or closes | |
| `split` | Two windows that go side by side, or back | |
| `window-open`, `window-close` | The window itself, on top of the sliding | yes |
| `overview` | All windows, when the overview opens and closes | |
| `panel-open`, `panel-close` | Launchers, panels and notifications | yes |
| `on-screen-keyboard` | The on-screen keyboard, in from its edge and out again | |
| `rotation` | The old picture, which fades into the new one | |

The styles are `fade`, `zoom`, `slide` and `none`. The curves are `linear`, `ease-out`,
`ease-in-out` and `spring`. What you leave out keeps its default:

```toml
[animations]
enabled = true       # false turns all of them off
speed = 1.0          # 2.0 is twice as fast

[animations.window-open]
style = "zoom"
duration = 200       # milliseconds
curve = "ease-out"
```

While your fingers are on the screen, windows follow them, whatever the settings say. The lock
screen always appears at once. Screenshots leave out panels that are just fading away.

Noctalia and Dux animate their launchers as well. Both run at the same time, so it does not take
longer. To leave it to the shell, set `enabled = false` for `panel-open` and `panel-close`.

## What tapwm leaves to other programs

tapwm handles the screen, input, gestures and window placement. Everything else is up
to other programs: the launcher, panel, wallpaper, notifications, lock screen and so on.
You can use a desktop shell that has all of these, or pick a program for each.

### A desktop shell

[Noctalia](https://noctalia.dev) 5.8 and [Dux](https://duxlabs.dev) 2.2 (formerly Dank
Material Shell) have been tried with tapwm in a virtual machine, and Dux on a Surface.
For Noctalia, put this in the settings file:

```toml
startup = ["noctalia"]
launcher = "noctalia msg panel-toggle launcher"
lock-command = "noctalia msg session lock || swaylock --indicator-idle-visible -c 1e1e1e"
```

For Dux:

```toml
startup = ["dms run"]
launcher = "dms ipc call launcher toggle"
lock-command = "dms ipc call lock lock || swaylock --indicator-idle-visible -c 1e1e1e"
```

Keep `swaylock` installed. If the shell crashes, or does not lock the screen within a few
seconds, `swaylock` takes over, so that you can still unlock it.

The shells do not know tapwm by name, so they leave out what they only offer for
compositors that they do know. What they call workspaces are the screenfuls on the strip here: one mark
for each, and a tap on it goes there. The empty screen after the last window has one while it shows. Dux reports that background blur is not supported,
which only means that see-through panels do not blur what is behind them.

`dms systemd enable` only knows a few compositors, and you do not need it with the
`startup` line above. If you would rather have systemd run Dux, leave it out of `startup`
and run this instead:

```sh
systemctl --user add-wants tapwm-session.service dms.service
```

### Separate programs

These are examples. Others that use the same protocols should work too.

| For | Program |
|---|---|
| Wallpaper | `swaybg`. Without one, the background is dark gray |
| Notifications | `mako` |
| Lock screen | `swaylock`, see [Lock screen](#lock-screen) |
| Turning off the screen when idle | `swayidle` with `wlopm` |
| Screenshots | `grim` |
| Clipboard history | `cliphist` with `wl-paste --watch` |
| Night light | `wlsunset` |
| Display scale and rotation | `wlr-randr` |

For example, for a wallpaper, notifications, and a screen that goes off after five
minutes:

```toml
startup = [
    "swaybg -m fill -i ~/tapwm/assets/wallpaper.jpg",
    "mako",
    "swayidle -w timeout 300 'wlopm --off \"*\"' resume 'wlopm --on \"*\"'",
]
```

### X11 apps

Apps that only know X11, such as many games and older programs, need `xwayland-satellite`
0.7 or newer. On Fedora:

```sh
sudo dnf install xwayland-satellite
```

There is nothing to set up. tapwm starts it when the first such app opens, and gives
everything that it starts the right `DISPLAY`. Set `x11-command = ""` to turn this off.

### File pickers, dark mode and screen sharing

Apps ask xdg-desktop-portal for these. Install it with two of its helpers. On Fedora:

```sh
sudo dnf install xdg-desktop-portal xdg-desktop-portal-gtk xdg-desktop-portal-wlr
```

On Alpine and Void the packages have the same names. There is nothing to enable. When
tapwm starts on a console, it tells D-Bus which screen to use, and systemd, if there is
one, that a graphical session has started. The portal waits for both. Without systemd,
start tapwm with `dbus-run-session` as shown [above](#without-systemd).

Portals older than 1.22 also need a file that says which helper does what:

```sh
mkdir -p ~/.config/xdg-desktop-portal
cp assets/tapwm-portals.conf ~/.config/xdg-desktop-portal/
```

Screen sharing also needs PipeWire, and has not been tried with a real app yet.

### Good to know

- A touch, key or click turns the screen on again and does nothing else.
- Of the display settings, only the scale and the rotation can be changed, and they are
  back to normal after a restart. `scale` in the settings file keeps the scale, but takes
  whole numbers only.
- Night light needs the real screen. It does not work when tapwm runs in a window.
- Not every app can use everything here, see [What apps may do](#what-apps-may-do). While
  the screen is locked, pictures only show the lock screen.

### Protocols

| For | Protocol |
|---|---|
| Panels, launchers, wallpaper, on-screen keyboards | wlr-layer-shell |
| Typing from on-screen keyboards | virtual-keyboard |
| Input methods and their suggestions | input-method v2, text-input v3 |
| Listing windows | wlr-foreign-toplevel-management, which can also switch and close them, and ext-foreign-toplevel-list |
| Workspace indicators | ext-workspace |
| Bringing a window to the front | xdg-activation |
| Dialogs | xdg-dialog, and xdg-foreign v1 and v2 for those of other programs |
| Lock screen | ext-session-lock |
| Noticing that the tablet is idle | ext-idle-notify, idle-inhibit |
| Turning the screen off | wlr-output-power-management |
| Night light | wlr-gamma-control |
| Display settings | wlr-output-management |
| Screenshots and recording | wlr-screencopy, ext-image-copy-capture |
| Clipboard history | wlr-data-control, ext-data-control |
| Recognizing sandboxed apps | security-context |

## Keyboards

When the keyboard is detached or folded back, tapwm starts the on-screen keyboard, and
stops it when the keyboard returns. The default is
[tapboard](tapboard/README.md), which is built along with tapwm. Set
`on-screen-keyboard` to use another one, or `on-screen-keyboard-auto = false` to show
it only with the gesture. tapboard follows the desktop between dark and light.

Some tablets report a second keyboard that does not exist. So when one keyboard is
detached, tapwm ignores any others until you type a letter on them. If you use an
external keyboard as well, press a letter on it to close the on-screen one.

After waking up, a keyboard cover often does not say whether it is folded back. So tapwm
waits for what you do first: if you touch the screen, the on-screen keyboard comes up, and
if you type a letter or use the touchpad of the cover, it does not. If it came up although
the cover is open, type a letter to close it.

### Chinese, Japanese and other input methods

`fcitx5` works with apps that support Wayland text fields, and shows its suggestions next
to the text cursor. Add it to the startup list. It gets what you type on a physical
keyboard only: the keys of the on-screen keyboard go straight to the app.

## Turning the screen

With `iio-sensor-proxy` installed, the screen turns along with the tablet while no
keyboard is attached. With a keyboard, it goes back to normal. On Fedora:

```sh
sudo dnf install iio-sensor-proxy
```

Without systemd, the service has to be started like any other, and may only accept
programs of a user that logged in through elogind.

Super+Shift+R keeps the screen as it is, for example to read in bed, and lets it turn
again. Super+R turns it by hand, also without a sensor. A turn made by hand, or in the
display settings of a shell, stays until you press Super+Shift+R. For a gesture, use the
actions `rotation-lock` and `rotate` in the settings file:

```toml
[[gesture]]
fingers = 3
swipe = "down"
edge = "top"
action = "rotation-lock"
```

Set `auto-rotate = false` if it should never turn by itself.

## Lock screen

Super+L or a four-finger swipe down from the top edge locks the screen. A separate
program draws the lock screen and checks your password. The default is `swaylock`; set
`lock-command` to use another one that supports the ext-session-lock protocol. tapwm
never sees whether a password was right, only that the program unlocked.

While the screen is locked, tapwm shows nothing but the lock screen and the on-screen
keyboard that it started itself. That one works as usual: it is there when the keyboard
is detached, and a two-finger swipe up from the bottom edge shows or hides it. Other
gestures and shortcuts are off, except for switching to another virtual terminal.

Install `swaylock` from your distribution, because it needs permission to check
passwords. Try it once before you rely on it. If it does not accept your password, press
Ctrl+Alt+F4, log in there and run `pkill -n -x tapwm`, which closes your apps.

The screen also locks before the tablet sleeps. tapwm hides everything itself, before the
lock program has even started, and holds up sleep until that is done. So the windows should
not show on waking, whatever the lock program or shell does. This needs systemd-logind or
elogind, which tell tapwm that the tablet is about to sleep.

Closing the cover locks the screen and turns it off at once, also with only seatd.
Opening it, or waking the tablet, turns the screen on again. Putting the tablet to sleep
is up to the system. systemd-logind ignores the cover for the first 30 seconds after
starting or waking up (`HoldoffTimeoutSec` in `logind.conf`), so it can take a while.
With only seatd, also run the lock program from whatever puts the tablet to sleep in
other ways, such as the power button.

Set `lock-on-sleep = false` to not lock in either case.

To also lock after five minutes without use, install `swayidle` and add it to the startup
list. Videos that are on screen prevent it, if their player asks for that.

```toml
startup = ["swayidle -w timeout 300 'swaylock -f -c 1e1e1e'"]
```

If something crashes while the screen is locked:

- The lock program: the screen stays locked and empty, and tapwm starts it again. It stops
  one that hangs, and takes turns between `lock-command` and `swaylock` until one works.
  Only if neither is installed does the screen unlock, because nothing else could do it.
- tapwm: your login on that console ends, so whoever holds the tablet gets a login prompt
  and not your shell. For this, `tapwm` runs as two processes, and the first one watches
  the second. If it cannot tell whether the screen was locked, it ends the login too. It
  does not apply when tapwm runs in a window.

## What apps may do

Panels, lock screens, clipboard managers and on-screen keyboards need more access than
ordinary apps should have. tapwm tries to keep that access from apps that run in a sandbox.
This is a small part of keeping a computer safe, and most of the work is done by Flatpak and
the portals.

tapwm is a young prototype. No security expert has reviewed it, and this part has only been
tried with a small test app and on one tablet. Please do not rely on it for anything
important, and report what you find.

| | Sandboxed app (Flatpak) | Any other program, without [limits](#limits-for-other-programs) |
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
[a portal](#file-pickers-dark-mode-and-screen-sharing), which decides whether to ask you.

**How tapwm tells them apart.** Flatpak itself marks the connection of each app it starts
(the security-context protocol), and the app should not be able to remove it. This needs Flatpak
1.15.6 or newer, built with support for it, which is up to your distribution: at the end of
2026, the package in Void had it and the one in Alpine did not. To check yours, open a
Flatpak app and look for its name in the log:

```sh
grep -a "starts in a sandbox" ~/.local/state/tapwm/tapwm.log
```

If nothing is there, tapwm treats Flatpak apps like any other program. The log is only
written when tapwm starts from the login screen.

**What this does not protect against**, as far as we know:

- Programs that you install normally. They can read and change your files, and so could
  replace your lock screen or tapwm itself. The [limits](#limits-for-other-programs) below
  make some things harder for them, but would not stop a determined one. A Flatpak is the safer choice for what you do not fully trust, but no guarantee.
- X11 apps from each other. They all share one X server, where each can see what you type
  into the others and what they show. That includes a Flatpak app with permission to use
  X11. It cannot see Wayland windows this way.
- Permissions that you give a Flatpak app. With access to your home folder, for example,
  it can change your settings. `flatpak info --show-permissions APP` lists them.
- Mistakes in tapwm, Flatpak, the portals or the system below them.

### Limits for other programs

By default, every program outside a sandbox may do everything in the table. You can limit that
to a list of programs, which only the administrator can change. This is new and
experimental. It has been tried with small tests and in memory, not on a tablet, and not
with Dux or Noctalia.

```sh
sudo install -Dm644 assets/programs.toml -t /etc/tapwm
sudoedit /etc/tapwm/programs.toml
tapwm --check-config
```

Then log out and in again. The file explains itself: it says which programs may take
screenshots, read the clipboard and so on. All others get what a sandboxed app gets. To turn
the limits off, remove the file.

When a program connects, tapwm asks the kernel which process that is, and which file it runs.
It has to be the file in the list. Also, tapwm itself or another program in the list has to have
started it, so that an app cannot just run `grim`. This needs Linux 6.5 or newer, but not
systemd. On an older kernel, the file has no effect.

Expect some things to stop working:

- `grim`, `wl-paste` and the like do nothing useful in a terminal. They still work from a
  gesture, as tapwm starts those.
- What a shell starts and then lets go of, as it does with apps, is not allowed more, even if
  it is in the list. A shell that was not started by tapwm, but by systemd for example, is not
  either.
- After an update, a program that is still running may lose its access until you start it again.

The log says what tapwm decided about each program, and why:

```sh
grep -a "Limits:" ~/.local/state/tapwm/tapwm.log
```

If no program that is installed may lock the screen, it does not lock.

**This is not a wall.** It stops programs that simply help themselves, not one that was
written to get around it. Such a program could still:

- change the settings of tapwm, or those of a shell in the list, which are in your home folder
- ask a program in the list for a favor. For example, Dux has commands for the clipboard
  history, and portals decide for themselves whether to ask you before a screenshot
- take over a running program with a debugger, unless your system prevents that. It does if
  `sysctl kernel.yama.ptrace_scope` says 1 or more.

### Locking and other users

**While the screen is locked**, tapwm sends keys to the lock screen only, past any input
method. If tapwm crashes then, it is meant to [end your login](#lock-screen).

**Other users of the same computer** should not be able to connect to tapwm, as long
as only you can open `XDG_RUNTIME_DIR`, which is how logind and elogind set it up. X11 apps
are turned off if `/tmp/.X11-unix` belongs to another user or if others may change what is
in it, because they could then pose as the X server. The log says so when that happens.

## Seeing what happens

To see gestures, keyboard changes and other events as they happen, set `event-command`.
With `mako` and `notify-send` installed, this shows them as notifications:

```toml
startup = ["mako"]
event-command = 'notify-send -t 3000 tapwm "$TAPWM_EVENT"'
```

## Roadmap

In no particular order:

- Typing with an input method on the on-screen keyboard
- External monitors
- Blurring what is behind see-through panels

To consider:

- An app with a graphical interface for the settings of tapwm and tapboard
- tap-shell, a desktop shell made for touch to go with tapwm

## Code

| File | What it does |
|---|---|
| `src/gesture.rs` | Recognizes gestures and decides which touches the app gets |
| `src/config.rs` | The settings file |
| `src/colors.rs` | The colors, and the file that matugen writes |
| `src/layers.rs` | Launchers, panels and other parts of a shell |
| `src/strip.rs` | Window positions, scrolling and animation |
| `src/floating.rs` | Which windows float, and where they go |
| `src/foreign.rs` | Lets dialogs belong to windows of other programs |
| `src/overview.rs` | Where windows go when all are shown at once |
| `src/animation.rs` | Settings for animations, and their curves |
| `src/panels.rs` | Lets launchers, panels and the on-screen keyboard come and go gently |
| `src/closing.rs` | Pictures of closed windows and panels, so that they can slide or fade away |
| `src/keyboards.rs` | Keyboard detaching and the on-screen keyboard |
| `src/virtual_keyboard.rs` | Typing from on-screen keyboards |
| `src/sandbox.rs` | Keeps sandboxed apps from features that are not meant for them |
| `src/limits.rs` | The list of programs that may do more than ordinary apps |
| `src/lock.rs` | Locking the screen |
| `src/lock_surface.rs` | Lets shells take down their lock screen without being cut off |
| `src/sleep.rs` | Locks before the tablet sleeps and when its cover closes |
| `src/rotation.rs` | Turns the screen along with the tablet |
| `src/watcher.rs` | Ends the login if tapwm dies while locked |
| `src/session.rs` | Tells D-Bus and systemd that a desktop is running |
| `src/x11.rs` | Starts the program that lets X11 apps run |
| `src/idle.rs` | Tells other programs when the tablet is not in use |
| `src/toplevels.rs` | The window list for panels |
| `src/workspaces.rs` | Workspace indicators for panels |
| `src/screen.rs` | Turning the screen off, and night light |
| `src/output_settings.rs` | Display settings |
| `src/capture.rs` | Screenshots and screen recording |
| `tapboard/` | The on-screen keyboard, a program of its own |
| `src/state.rs` | Compositor state and the main loop's bookkeeping |
| `src/handlers.rs` | Wayland protocols |
| `src/input.rs` | Touch, pointer and keyboard routing |
| `src/render.rs` | What to draw |
| `src/backend/` | Real screen, desktop window, and in-memory for tests |

`cargo test` runs the whole compositor in memory with real Wayland clients and
simulated fingers. It needs no screen.

Unsafe code is denied by default. There are four exceptions, each marked with the reason
it is sound. Three are calls that Smithay and calloop require, and one copies
screenshots into memory shared with the program that asked for them.

## License

[MIT](LICENSE). The font in tapboard and the wallpaper have their own terms, in
[tapboard/assets](tapboard/assets/DejaVuSans-LICENSE.txt) and
[assets](assets/README.md).
