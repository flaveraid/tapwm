# tapwm

A touch-first scrolling Wayland compositor for Linux tablets, written in Rust on
[Smithay](https://github.com/Smithay/smithay). It is an early prototype.

Each window fills the screen, and windows sit side by side on a strip. Swipe left
or right with three fingers to move along it, or up to put two of them side by side.

## Build

Install Rust 1.85 or newer and the development libraries. On Fedora:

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
| Four-finger tap | Open a terminal (`foot`) |
| Four-finger swipe up | Open the launcher (`fuzzel`) |
| Four-finger swipe down from the top edge | Lock the screen (`swaylock`) |
| Swipe up from the bottom edge | Open the launcher (`fuzzel`) |
| Two-finger swipe up from the bottom edge | Show or hide the on-screen keyboard |
| Tap outside the launcher | Close the launcher |
| Any other one or two finger touch | Goes to the app |
| Super+Left, Super+Right | Move between windows |
| Super+Return | Open a terminal |
| Super+D | Open the launcher |
| Super+S | Put two windows side by side, or undo it |
| Super+K | Show or hide the on-screen keyboard |
| Super+Q | Close the window |
| Super+L | Lock the screen |
| Super+Shift+E | Quit |
| Ctrl+Alt+F1 to F12 | Switch virtual terminal |

Three and four finger swipes work the same on a touchpad. Swipes from an edge need the
touchscreen. A four-finger tap on a touchpad has to last about a fifth of a second.

The Super shortcuts also work on the on-screen keyboard: tap Super, then the other key.

When tapwm runs in a window, use Alt in place of Super. `tapwm --help` lists the
command-line options.

## Settings

Settings are in `~/.config/tapwm/config.toml`:

- gestures, and regions of the screen with gestures of their own
- touchpad options, such as natural scrolling, tapping and speeds
- the width of the line between two windows
- the terminal, launcher, lock screen and on-screen keyboard, and programs to start along with tapwm
- commands to run when the keyboard is attached or detached

Start from the defaults, which explain every setting:

```sh
mkdir -p ~/.config/tapwm
./target/release/tapwm --print-config > ~/.config/tapwm/config.toml
```

tapwm picks up changes when you save the file, except for `scale`, `startup` and
`ignore-keyboards`, which need a restart. It skips entries with mistakes, and
`tapwm --check-config` explains what is wrong with them.

## What tapwm leaves to other programs

tapwm handles the screen, input, gestures and window placement. Launchers, panels,
on-screen keyboards and notifications are separate programs that connect through the
layer-shell protocol. Lock screens use ext-session-lock, and programs that wait for the
tablet to be idle use ext-idle-notify. On-screen keyboards type through the
virtual-keyboard protocol. Panels can list, switch and close windows through the
wlr-foreign-toplevel-management protocol.

The wallpaper is a separate program too, and without one the background is dark gray.
To start `swaybg` along with tapwm, change this line in the settings file:

```toml
startup = ["swaybg -m fill -i ~/tapwm/assets/wallpaper.jpg"]
```

## Keyboards

When the keyboard is detached or folded back, tapwm starts the on-screen keyboard, and
stops it when the keyboard returns. The default is
[tapboard](tapboard/README.md), which is built along with tapwm. Set
`on-screen-keyboard` to use another one, or `on-screen-keyboard-auto = false` to show
it only with the gesture.

Some tablets report a second keyboard that does not exist. So when one keyboard is
detached, tapwm ignores any others until you type a letter on them. If you use an
external keyboard as well, press a letter on it to close the on-screen one.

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

To also lock after five minutes without use, and before the tablet sleeps, install
`swayidle` and add it to the startup list. Videos that are on screen prevent the first,
if their player asks for that.

```toml
startup = ["swayidle -w timeout 300 'swaylock -f -c 1e1e1e' before-sleep 'swaylock -f -c 1e1e1e'"]
```

`before-sleep` needs systemd-logind or elogind. With only seatd, run the lock program
from whatever puts the tablet to sleep.

If something crashes while the screen is locked:

- The lock program: the screen stays locked and empty, and tapwm starts it again.
- tapwm: your login on that console ends, so whoever holds the tablet gets a login prompt
  and not your shell. For this, `tapwm` runs as two processes, and the first one watches
  the second. It does not apply when tapwm runs in a window.

## Seeing what happens

To see gestures, keyboard changes and other events as they happen, set `event-command`.
With `mako` and `notify-send` installed, this shows them as notifications:

```toml
startup = ["mako"]
event-command = 'notify-send -t 3000 tapwm "$TAPWM_EVENT"'
```

## Roadmap

For full desktop shells such as Noctalia and Dux (formerly Dank Material Shell):

- Turning off the screen when the tablet is idle
- Screenshots and screen capture, which Noctalia also uses to blur its lock screen
- Clipboard history
- Display settings and night light
- Workspace indicators. tapwm has one strip of windows and no workspaces, so what these
  should show is still open.

Also, in no particular order:

- Screen rotation
- Suggestion pop-ups from input methods
- External monitors
- X11 apps

## Code

| File | What it does |
|---|---|
| `src/gesture.rs` | Recognizes gestures and decides which touches the app gets |
| `src/config.rs` | The settings file |
| `src/layers.rs` | Launchers, panels and other parts of a shell |
| `src/strip.rs` | Window positions, scrolling and animation |
| `src/closing.rs` | Pictures of closed windows, so that they can slide away |
| `src/keyboards.rs` | Keyboard detaching and the on-screen keyboard |
| `src/virtual_keyboard.rs` | Typing from on-screen keyboards |
| `src/lock.rs` | Locking the screen |
| `src/watcher.rs` | Ends the login if tapwm dies while locked |
| `src/idle.rs` | Tells other programs when the tablet is not in use |
| `src/toplevels.rs` | The window list for panels |
| `tapboard/` | The on-screen keyboard, a program of its own |
| `src/state.rs` | Compositor state and the main loop's bookkeeping |
| `src/handlers.rs` | Wayland protocols |
| `src/input.rs` | Touch, pointer and keyboard routing |
| `src/render.rs` | What to draw |
| `src/backend/` | Real screen, desktop window, and in-memory for tests |

`cargo test` runs the whole compositor in memory with real Wayland clients and
simulated fingers. It needs no screen.

Unsafe code is denied by default. The three exceptions are calls that Smithay and
calloop require, each marked with the reason it is sound.

## License

[MIT](LICENSE). The font in tapboard and the wallpaper have their own terms, in
[tapboard/assets](tapboard/assets/DejaVuSans-LICENSE.txt) and
[assets](assets/README.md).
