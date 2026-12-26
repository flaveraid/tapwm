# Without systemd

tapwm has been tried in a virtual machine on Alpine (OpenRC, musl, seatd) and on Void
(runit, glibc, elogind). For the touchscreen of a Surface you still need a kernel with
the linux-surface patches.

It needs three things that systemd would otherwise take care of:

- `udev`, to find the screen and input devices. eudev will do.
- `seatd` or `elogind`, to open them without being root.
- `XDG_RUNTIME_DIR`. elogind sets it when you log in. With seatd, do that yourself.

With elogind, the [power button](controls.md#the-power-button) works as it does with systemd. With
only seatd, sleep and powering off are up to another program, such as acpid.

## Alpine

```sh
apk add cargo gcc musl-dev pkgconf wayland-dev libinput-dev libseat-dev eudev-dev \
    mesa-dev libxkbcommon-dev libdrm-dev pixman-dev linux-pam-dev \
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
    pixman-devel pam-devel eudev elogind dbus mesa-dri dejavu-fonts-ttf foot fuzzel swaylock
ln -s /etc/sv/dbus /etc/sv/elogind /var/service/
```

Log out and in again before you start tapwm.

On both, start it with `dbus-run-session -- ./target/release/tapwm` if you use programs
that need D-Bus, such as notifications.
