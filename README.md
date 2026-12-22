# tapwm

A touch-first scrolling Wayland compositor for Linux tablets, written in Rust on
[Smithay](https://github.com/Smithay/smithay). It is an early prototype.

Each window fills the screen, and windows sit side by side on a strip. Swipe left
or right with three fingers to move along it, or up to put two of them side by side.

## Build

Install Rust and the development libraries. On Fedora:

```sh
sudo dnf install cargo gcc pkgconf-pkg-config wayland-devel libinput-devel \
    libseat-devel systemd-devel mesa-libgbm-devel mesa-libEGL-devel \
    libxkbcommon-devel libdrm-devel pixman-devel foot fuzzel
```

`systemd-devel` is only there for `libudev`. On a distro without systemd, use its
`eudev` or `libudev` package.

```sh
cargo build --release
```

## Try it on your desktop

Run it from a terminal and it opens as a window:

```sh
./target/release/tapwm -e foot -e foot
```

If the desktop has a touchscreen, touches inside the window should work, provided the
desktop does not claim three-finger swipes itself. Otherwise use the shortcuts.

## Run it on the tablet

There is no touch gesture to quit yet, so attach the keyboard again for that.

1. Press Ctrl+Alt+F3 for a text console and log in.
2. Run `./target/release/tapwm -e foot -e foot`.
3. Press Super+Shift+E to quit.

This needs one of systemd-logind, elogind or seatd running. The Surface touchscreen
also needs the [linux-surface](https://github.com/linux-surface/linux-surface)
kernel.

If something goes wrong, run it with a log and look at `tapwm.log`:

```sh
TAPWM_LOG=debug ./target/release/tapwm -e foot 2> tapwm.log
```

## Controls

| Input | Action |
|---|---|
| Three-finger swipe left or right | Move between windows |
| Three-finger swipe down | Close the window |
| Three-finger swipe up | Put the window next to its neighbour, or back on its own |
| Drag the separator between two windows | Resize them |
| Four-finger tap | Open a terminal (`foot`) |
| Four-finger swipe up | Open the launcher (`fuzzel`) |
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
| Super+Shift+E | Quit |
| Ctrl+Alt+F1 to F12 | Switch virtual terminal |

Three and four finger swipes work the same on a touchpad. Swipes from an edge need the
touchscreen. A four-finger tap on a touchpad has to last about a fifth of a second.

When tapwm runs in a window, use Alt in place of Super. `tapwm --help` lists the
command-line options.

## Settings

Gestures, regions of the screen with their own gestures, touchpad options such as
natural scrolling, and programs to start are set in `~/.config/tapwm/config.toml`. Start from the defaults, which explain every
setting:

```sh
mkdir -p ~/.config/tapwm
./target/release/tapwm --print-config > ~/.config/tapwm/config.toml
```

tapwm picks up changes when you save the file. It skips entries with mistakes, and
`tapwm --check-config` explains what is wrong with them.

## What tapwm leaves to other programs

tapwm handles the screen, input, gestures and window placement. Launchers, panels,
on-screen keyboards and notifications are separate programs that connect through the
layer-shell protocol. Panels can list, switch and close windows through the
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

To see gestures, keyboard changes and other events as they happen, set `event-command`
in the settings file. The comment there shows how to turn them into notifications.

## Not there yet

- Locking the screen
- Suggestion pop-ups from input methods
- Screen rotation, external monitors, and X11 apps

## Code

| File | What it does |
|---|---|
| `src/gesture.rs` | Recognizes gestures and decides which touches the app gets |
| `src/config.rs` | The settings file |
| `src/layers.rs` | Launchers, panels and other parts of a shell |
| `src/strip.rs` | Window positions, scrolling and animation |
| `src/keyboards.rs` | Keyboard detaching and the on-screen keyboard |
| `src/virtual_keyboard.rs` | Typing from on-screen keyboards |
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
