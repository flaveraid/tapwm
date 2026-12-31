# Without systemd

Requirements:

- `udev` or `eudev`
- `seatd` or `elogind`
- `XDG_RUNTIME_DIR`: set by elogind; with seatd, set it yourself

With seatd only, tapwm cannot sleep or power off. Use another program, such as acpid.

## Alpine

```sh
apk add cargo gcc musl-dev pkgconf wayland-dev libinput-dev libseat-dev eudev-dev \
    mesa-dev libxkbcommon-dev libdrm-dev pixman-dev pulseaudio-dev \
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

## Void

```sh
xbps-install -S cargo gcc pkg-config wayland-devel libinput-devel libseat-devel \
    eudev-libudev-devel libgbm-devel MesaLib-devel libxkbcommon-devel libdrm-devel \
    pixman-devel pulseaudio-devel eudev elogind dbus mesa-dri dejavu-fonts-ttf foot fuzzel swaylock
ln -s /etc/sv/dbus /etc/sv/elogind /var/service/
```

Log out and in again.

## Start

[Build](install.md#from-source), then start with D-Bus, which notifications and file pickers need:

```sh
dbus-run-session -- ./target/release/tapwm
```
