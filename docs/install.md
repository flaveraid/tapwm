# Install

## Fedora

Fedora 45 (`x86_64` and `aarch64` in the spec; Copr instructions below use `x86_64`). Packages come
from [Copr](https://copr.fedorainfracloud.org/coprs/flaveraid/tapwm/), not from Fedora itself.

```sh
sudo dnf copr enable flaveraid/tapwm fedora-45-x86_64
sudo dnf install tapwm
```

Log out and choose tapwm on the login screen.

| Package | Contents | Installed by default |
|---|---|---|
| `tapwm` | Compositor, [tap-profile](profiling.md) | Yes |
| `tapboard` | [On-screen keyboard](on-screen-keyboard.md) | Yes |
| `tap-settings` | [Settings app](settings-app.md) | Yes |
| `tap-shell` | [Shell](bar.md), [tap-lock](lock-screen.md#tap-lock), [tap-progress](bar.md#progress) | Yes (recommended by `tap-settings`) |

- To enable the shell at login, [add it to `startup`](bar.md#setup).
- To skip optional programs, add `--setopt=install_weak_deps=False`. Keep `swaylock`; it is the fallback
  [lock screen](lock-screen.md).
- Log out and in again after an update.
- Where other pages say `assets/`, use `/usr/share/tapwm/`.

**Switching from a manual install:** [remove it](#uninstall) first. Copies in `/usr/local/bin` take precedence
over the package. If `/etc/tapwm/programs.toml` lists tapboard, change its path to `/usr/bin/tapboard`;
otherwise the on-screen keyboard does not appear, not even on the lock screen.

## From source

Requires Rust 1.87 or newer and 2 to 3 GB of free memory. Dependencies on Fedora:

```sh
sudo dnf install cargo gcc pkgconf-pkg-config wayland-devel libinput-devel \
    libseat-devel systemd-devel mesa-libgbm-devel mesa-libEGL-devel \
    libxkbcommon-devel libdrm-devel pixman-devel pam-devel xkeyboard-config \
    dbus-daemon xorg-x11-server-Xvfb foot fuzzel swaylock
```

Dependencies on Debian and Ubuntu:

```sh
sudo apt-get install -y --no-install-recommends \
    cargo gcc pkg-config libwayland-dev \
    dbus-daemon libseat-dev libinput-dev libudev-dev libgbm-dev libegl-dev \
    libxkbcommon-dev libdrm-dev libpixman-1-dev libpam0g-dev xkb-data xvfb
```

For Alpine and Void, see [Without systemd](without-systemd.md).

```sh
cargo build --release
```

During development, `cargo build` (debug) avoids the slow `lto = "fat"` release link.

### Run in a window

```sh
./target/release/tapwm -e foot -e foot
```

Shortcuts use Alt instead of Super.

### Run on a console

Requires systemd-logind, elogind or seatd. Surface touchscreens also need the
[linux-surface](https://github.com/linux-surface/linux-surface) kernel.

1. Attach a keyboard. No default touch gesture quits tapwm.
2. Press Ctrl+Alt+F3 and log in.
3. Run `./target/release/tapwm -e foot -e foot`.
4. Press Super+Shift+E to quit.

### Add to the login screen

Repeat after each build.

```sh
sudo install -Dm755 target/release/tapwm target/release/tapboard target/release/tap-shell \
    target/release/tap-progress target/release/tap-settings target/release/tap-profile \
    assets/tapwm-session -t /usr/local/bin
sudo install -Dm644 assets/tapwm.desktop -t /usr/share/wayland-sessions
sudo install -Dm644 assets/tap-settings.desktop -t /usr/local/share/applications
sudo install -Dm644 assets/tap-settings.svg -t /usr/local/share/icons/hicolor/scalable/apps
sudo install -Dm644 assets/tapwm-portals.conf -t /usr/share/xdg-desktop-portal
sudo install -Dm644 assets/wallpaper.jpg -t /usr/share/tapwm
sudo install -Dm644 assets/matugen/tapwm.toml tapui/assets/matugen/tap-shell.toml \
    tapboard/assets/matugen/tapboard.toml -t /usr/share/tapwm/matugen
```

tap-lock has [its own steps](lock-screen.md#tap-lock).

### Uninstall

Run this before installing the packages, not after: some of the paths are the same.

```sh
sudo rm -f /usr/local/bin/tapwm /usr/local/bin/tapboard /usr/local/bin/tap-shell \
    /usr/local/bin/tap-progress /usr/local/bin/tap-settings /usr/local/bin/tapwm-session \
    /usr/local/bin/tap-profile /usr/local/bin/tap-lock /etc/pam.d/tap-lock \
    /usr/share/wayland-sessions/tapwm.desktop /usr/local/share/applications/tap-settings.desktop \
    /usr/local/share/icons/hicolor/scalable/apps/tap-settings.svg \
    /usr/share/xdg-desktop-portal/tapwm-portals.conf /usr/share/tapwm/wallpaper.jpg \
    /usr/share/tapwm/matugen/tapwm.toml /usr/share/tapwm/matugen/tap-shell.toml \
    /usr/share/tapwm/matugen/tapboard.toml
```
