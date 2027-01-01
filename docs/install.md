# Install

Install `tapwm` from Fedora Copr packages or build it from source with Cargo. Packages give you automatic updates and login-screen entries; source builds let you run nested in a window or on non-Fedora distros.

```sh
sudo dnf copr enable flaveraid/tapwm fedora-45-x86_64
sudo dnf install tapwm tap-shell
```

## Fedora

Fedora 45 packages come from [Copr](https://copr.fedorainfracloud.org/coprs/flaveraid/tapwm/), not official Fedora repos. The spec targets `x86_64` and `aarch64`; the command above enables `x86_64`.

| Package | Contents | Default |
|---|---|---|
| `tapwm` | Compositor | Yes |
| `tapboard` | [On-screen keyboard](on-screen-keyboard.md) | Yes |
| `tap-shell` | [Bar, Home, control panel, notifications](bar.md) | Optional |

Log out and pick `tapwm` on the login screen.

- **Enable the shell:** Add `tap-shell` to `startup` in `~/.config/tapwm/config.toml` ([setup](bar.md#setup)).
- **Skip optional apps:** Pass `--setopt=install_weak_deps=False`, but keep `swaylock` because it is the default lock screen.
- **After updates:** Log out and back in so the new compositor binary loads.
- **Asset paths:** Where other docs say `assets/`, use `/usr/share/tapwm/`.

> **Warning:** If you installed manually before, [uninstall it](#uninstall) first. Binaries in `/usr/local/bin` override the packaged ones.

## From source

Requires Rust 1.87 or newer and 2–3 GB of free RAM. Install build and runtime dependencies first.

**Fedora:**

```sh
sudo dnf install cargo gcc pkgconf-pkg-config wayland-devel libinput-devel \
    libseat-devel systemd-devel mesa-libgbm-devel mesa-libEGL-devel \
    libxkbcommon-devel libdrm-devel pixman-devel pulseaudio-libs-devel xkeyboard-config \
    dbus-daemon xorg-x11-server-Xvfb foot fuzzel swaylock
```

**Debian and Ubuntu:**

```sh
sudo apt-get install -y --no-install-recommends \
    cargo gcc pkg-config libwayland-dev \
    dbus-daemon libseat-dev libinput-dev libudev-dev libgbm-dev libegl-dev \
    libxkbcommon-dev libdrm-dev libpixman-1-dev libpulse-dev xkb-data xvfb
```

For Alpine and Void, see [Without systemd](without-systemd.md). Build with:

```sh
cargo build --release
```

> **Warning:** Release builds use `lto = "fat"` and link slowly. Use `cargo build` (debug) while iterating.

### Run in a window

Test `tapwm` nested inside your current desktop without logging out:

```sh
./target/release/tapwm -e foot -e foot
```

When running nested inside another desktop, `Super` shortcuts that do not include `Alt` use `Alt` instead so they do not clash with your outer desktop.

### Run on a console

Requires `systemd-logind`, `elogind`, or `seatd`. Surface touchscreens also need the [linux-surface](https://github.com/linux-surface/linux-surface) kernel.

1. Attach a keyboard (no default touch gesture quits `tapwm`).
2. Press `Ctrl+Alt+F3` and log in.
3. Run `./target/release/tapwm -e foot -e foot`.
4. Press `Super+Shift+E` to quit.

### Add to the login screen

Repeat this step after each rebuild:

```sh
sudo install -Dm755 target/release/tapwm target/release/tapboard target/release/tap-shell \
    assets/tapwm-session -t /usr/bin
sudo install -Dm644 assets/tapwm.desktop -t /usr/share/wayland-sessions
sudo install -Dm644 assets/tapwm-portals.conf -t /usr/share/xdg-desktop-portal
sudo install -Dm644 assets/60-tap-shell.rules -t /usr/lib/udev/rules.d
sudo install -Dm644 assets/wallpaper.jpg -t /usr/share/tapwm
sudo install -Dm644 assets/matugen/* tapui/assets/matugen/* tapboard/assets/matugen/* \
    -t /usr/share/tapwm/matugen
```

### Uninstall

> **Warning:** Run this *before* installing Fedora packages, not after. They share the same file paths.

```sh
sudo rm -f /usr/bin/tapwm /usr/bin/tapboard /usr/bin/tap-shell /usr/bin/tapwm-session \
    /usr/share/wayland-sessions/tapwm.desktop \
    /usr/share/xdg-desktop-portal/tapwm-portals.conf \
    /usr/lib/udev/rules.d/60-tap-shell.rules
sudo rm -rf /usr/share/tapwm
```
