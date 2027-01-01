# Without systemd

`tapwm` runs without systemd as long as you have `udev` or `eudev`, plus `seatd` or `elogind` for device access. Start it with `dbus-run-session` so notifications and file pickers work.

```sh
dbus-run-session -- ./target/release/tapwm
```

> **Warning:** With `seatd` alone, `tapwm` cannot sleep or power off. Handle those with another tool such as `acpid`.

## Alpine

Install dependencies, enable `udev` and `seatd`, and add your user to the `seat` group:

```sh
apk add cargo gcc musl-dev pkgconf wayland-dev libinput-dev libseat-dev eudev-dev \
    mesa-dev libxkbcommon-dev libdrm-dev pixman-dev pulseaudio-dev \
    eudev udev-init-scripts-openrc seatd seatd-openrc dbus \
    mesa-dri-gallium mesa-egl mesa-gbm font-dejavu foot fuzzel swaylock
for service in udev udev-trigger udev-settle; do rc-update add $service sysinit; done
rc-update add udev-postmount default
rc-update add seatd default
adduser "$USER" seat
```

`seatd` does not set `XDG_RUNTIME_DIR`. Add this to `~/.profile`, then restart:

```sh
if [ -z "$XDG_RUNTIME_DIR" ]; then
    export XDG_RUNTIME_DIR=/tmp/runtime-$(id -u)
    mkdir -p -m 700 "$XDG_RUNTIME_DIR"
fi
```

## Void

Install dependencies and enable `dbus` and `elogind`, then log out and back in:

```sh
xbps-install -S cargo gcc pkg-config wayland-devel libinput-devel libseat-devel \
    eudev-libudev-devel libgbm-devel MesaLib-devel libxkbcommon-devel libdrm-devel \
    pixman-devel pulseaudio-devel eudev elogind dbus mesa-dri dejavu-fonts-ttf foot fuzzel swaylock
ln -s /etc/sv/dbus /etc/sv/elogind /var/service/
```

`elogind` sets `XDG_RUNTIME_DIR` automatically.

## Start

[Build from source](install.md#from-source), then launch inside a D-Bus session:

```sh
dbus-run-session -- ./target/release/tapwm
```

## Edge cases

- **No rotation sensor:** Without systemd, `iio-sensor-proxy` may only work under `elogind`.
- **External monitor brightness:** `60-tap-shell.rules` grants `/dev/i2c-*` access under `logind` or `elogind`. With `seatd` alone, add your user to the `i2c` group or configure equivalent permissions.
