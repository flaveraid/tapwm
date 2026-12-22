# tapwm

A touch-first scrolling Wayland compositor for Linux tablets, written in Rust on
[Smithay](https://github.com/Smithay/smithay). It is an early prototype.

Each window fills the screen, and windows sit side by side on a strip. Swipe left
or right with three fingers to move along it.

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

Keep the keyboard attached, because there is no touch gesture to quit yet.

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
| Four-finger tap | Open a terminal (`foot`) |
| Swipe up from the bottom edge | Open the launcher (`fuzzel`) |
| Tap outside the launcher | Close the launcher |
| Any other one or two finger touch | Goes to the app |
| Super+Left, Super+Right | Move between windows |
| Super+Return | Open a terminal |
| Super+D | Open the launcher |
| Super+Q | Close the window |
| Super+Shift+E | Quit |
| Ctrl+Alt+F1 to F12 | Switch virtual terminal |

When tapwm runs in a window, use Alt in place of Super. `tapwm --help` lists the
command-line options.

## Settings

Gestures, regions of the screen with their own gestures, and programs to start
are set in `~/.config/tapwm/config.toml`. Start from the defaults, which explain every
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
layer-shell protocol. The same goes for the
wallpaper, and without one the background is dark gray. To start `swaybg` along with
tapwm, add this to the settings file:

```toml
startup = ["swaybg -m fill -i ~/tapwm/assets/wallpaper.jpg"]
```

## Not there yet

- Two windows side by side
- Reacting to the keyboard being detached, and an on-screen keyboard
- Screen rotation, external monitors, and X11 apps

## Code

| File | What it does |
|---|---|
| `src/gesture.rs` | Recognizes gestures and decides which touches the app gets |
| `src/config.rs` | The settings file |
| `src/layers.rs` | Launchers, panels and other parts of a shell |
| `src/strip.rs` | Window positions, scrolling and animation |
| `src/state.rs` | Compositor state and the main loop's bookkeeping |
| `src/handlers.rs` | Wayland protocols |
| `src/input.rs` | Touch, pointer and keyboard routing |
| `src/render.rs` | What to draw |
| `src/backend/` | Real screen, desktop window, and in-memory for tests |

`cargo test` runs the whole compositor in memory with real Wayland clients and
simulated fingers. It needs no screen.

Unsafe code is denied by default. The three exceptions are calls that Smithay and
calloop require, each marked with the reason it is sound.
