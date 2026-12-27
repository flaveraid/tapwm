# Install and run

On Fedora 45 you can [install a package](packaging.md#install). It brings what tapwm needs, and
adds it to the login screen. The rest of this page is for building it yourself. Run the commands
from the folder with the tapwm source.

## Build

Install Rust 1.87 or newer and the development libraries. On Fedora:

```sh
sudo dnf install cargo gcc pkgconf-pkg-config wayland-devel libinput-devel \
    libseat-devel systemd-devel mesa-libgbm-devel mesa-libEGL-devel \
    libxkbcommon-devel libdrm-devel pixman-devel pam-devel foot fuzzel swaylock swaybg
```

`systemd-devel` is only there for `libudev`. tapwm does not need systemd; see
[Without systemd](without-systemd.md) for Alpine and Void.

```sh
cargo build --release
```

This builds `target/release/tapwm`, `target/release/tapboard`, the on-screen keyboard,
`target/release/tap-settings`, the [settings app](settings-app.md), and three that are optional:
`target/release/tap-shell`, a [gesture bar](tap-shell.md), `target/release/tap-progress`, which shows
[the progress of terminals](tap-shell.md#in-a-terminal) on that, and `target/release/tap-lock`, a
[lock screen](lock-screen.md#tap-lock).
It can take several minutes, and needs 2 to 3 GB of free memory near the end, because it optimizes
each program as a whole. `cargo build` is quicker, for trying out changes to the code.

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

Before you try the lock screen, see [Lock screen](lock-screen.md).

This needs one of systemd-logind, elogind or seatd running. The Surface touchscreen
also needs the [linux-surface](https://github.com/linux-surface/linux-surface)
kernel.

If something goes wrong, see [how to get a log](troubleshooting.md#get-a-log).

## Starting from the login screen

This puts tapwm in the list of sessions on the login screen. Run it again after each new
build:

```sh
sudo install -Dm755 target/release/tapwm target/release/tapboard target/release/tap-shell \
    target/release/tap-progress target/release/tap-settings assets/tapwm-session -t /usr/local/bin
sudo install -Dm644 assets/tapwm.desktop -t /usr/share/wayland-sessions
sudo install -Dm644 assets/tap-settings.desktop -t /usr/local/share/applications
sudo install -Dm644 assets/tap-settings.svg -t /usr/local/share/icons/hicolor/scalable/apps
```

To undo it, for example before you install a package:

```sh
sudo rm /usr/local/bin/tapwm /usr/local/bin/tapboard /usr/local/bin/tap-shell \
    /usr/local/bin/tap-progress /usr/local/bin/tap-settings /usr/local/bin/tapwm-session \
    /usr/share/wayland-sessions/tapwm.desktop /usr/local/share/applications/tap-settings.desktop \
    /usr/local/share/icons/hicolor/scalable/apps/tap-settings.svg
```

If you installed [tap-lock](lock-screen.md#tap-lock) too, also remove `/usr/local/bin/tap-lock` and
`/etc/pam.d/tap-lock`.

This has been tried with GDM and SDDM. The [log](troubleshooting.md#get-a-log) goes to a file
of its own then.
