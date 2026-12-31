# Control panel

Swipe down from the top edge (tapwm), press Super+C, or tap the time on the bar. Push it up (when opened from the top
edge) or tap beside it to close. From the time, or with Super+C in desktop mode, it opens in the corner next to it.
Requires [tap-shell](bar.md).

Controls only appear if the hardware and software for them are present:

| Control | Requires |
|---|---|
| [Brightness](#brightness) | logind or elogind, or write access to `/sys/class/backlight`. Monitors need DDC/CI |
| [Volume and microphone](#sound) | PipeWire with `pipewire-pulse`, or PulseAudio |
| [Wi-Fi](#wi-fi) | Wi-Fi and NetworkManager |
| [Bluetooth](#bluetooth) | Bluetooth and BlueZ |
| Do not disturb | tap-shell owns notifications |
| Rotation lock | tapwm, and no physical keyboard attached |
| Auto keyboard | tapwm, an on-screen keyboard, and no physical one attached |
| [Power profile](power.md#power-profiles) | power-profiles-daemon or TuneD |
| [Power menu](#power-menu) | tapwm (Lock, Log out) and/or logind or elogind (Sleep, Reboot, Power off) |

Below them are [notifications](notifications.md).

- **Auto keyboard:** turns [showing by itself](on-screen-keyboard.md#when-it-shows) on or off.

## Brightness

The slider is for the built-in screen, and follows the brightness buttons and other programs.

- **Tap the arrow:** list the screens, to set the brightness of a monitor instead. It only appears if there is a choice.

Monitors do not tell about changes, so their brightness is read each time the panel opens. A monitor is not listed if:

- DDC/CI is off in its own menu, or the monitor, dock or adapter does not support it.
- Your user may not use `/dev/i2c-*`. The `60-tap-shell.rules` file for udev allows it, with logind or elogind. It
  works after a restart. With only seatd, your user needs access in another way, such as an `i2c` group.

## Sound

One slider is for the output in use and one for the microphone. Each has the name of its device on it, and follows the
volume buttons and other programs.

- **Tap the symbol:** mute or unmute. Sliding also unmutes.
- **Tap the arrow:** list the devices, to use another one. It only appears if there is a choice. Devices that are
  unplugged are not listed.

## Wi-Fi

Tap to turn it on or off. NetworkManager keeps the choice after a restart, and connects to saved networks by itself. To
join a new network, use another program, such as `nmtui`.

| Text | Meaning |
|---|---|
| Name of a network | Connected |
| Not connected | On, without a network |
| Wi-Fi | Off |
| Wi-Fi blocked | Turned off by a switch on the device or its firmware |
| Wi-Fi not allowed | Your user may not turn it on or off |

## Bluetooth

Tap to turn it on or off. This disconnects everything, also keyboards and mice. BlueZ turns it on again after a restart,
unless `AutoEnable=false` is in `/etc/bluetooth/main.conf`. To pair a new device, use another program, such as
`bluetoothctl`.

| Text | Meaning |
|---|---|
| Name of a device, or how many | Connected |
| Bluetooth | On without a device, or off |
| Bluetooth, faded | Something blocks it, such as airplane mode, or your user may not turn it on or off |

## Power menu

- **Tap:** Lock, Sleep.
- **Hold for 0.9 seconds:** Log out, Reboot, Power off. Log out ends tapwm.

To open it with the [power button](power.md#power-button): `power-button = "power-menu"`.
