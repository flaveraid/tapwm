# Control panel

Swipe down from the top edge (tapwm), press Super+C, or tap the time on the bar. Push it up (when opened from the top
edge) or tap beside it to close. From the time, or with Super+C in desktop mode, it opens in the corner next to it.
Requires [tap-shell](bar.md).

Controls only appear if the hardware and software for them are present:

| Control | Requires |
|---|---|
| Brightness | logind or elogind, or write access to `/sys/class/backlight` |
| Brightness of monitors | `ddcutil`, access to `/dev/i2c-*`, and DDC/CI turned on in the monitor's menu |
| Volume and microphone | PipeWire and `wpctl` (WirePlumber) |
| [Wi-Fi](#wi-fi) | NetworkManager |
| [Bluetooth](#bluetooth) | BlueZ |
| [Mobile data](#mobile-data) | Modem, NetworkManager and ModemManager |
| Airplane mode | Wi-Fi, Bluetooth or mobile data |
| Do not disturb | tap-shell owns notifications |
| Rotation lock | tapwm, and no physical keyboard attached |
| Auto keyboard | tapwm, an on-screen keyboard, and no physical one attached |
| [Power profile](power.md#power-profiles) | power-profiles-daemon or TuneD |
| Settings | [tap-settings](settings-app.md) |
| [Power menu](#power-menu) | tapwm (Lock, Log out) and/or logind or elogind (Sleep, Reboot, Power off) |

Below them are apps [running in the background](tray.md) and [notifications](notifications.md).

- **Several monitors, outputs or microphones:** tap the end of the slider to choose one.
- **Auto keyboard:** turns [showing by itself](on-screen-keyboard.md#when-it-shows) on or off.
- **Airplane mode:** single radios can be turned on again while it is active.

## Wi-Fi

Tap **Wi-Fi** to turn it on or off, or the arrow for the list of networks. Tap a network to connect or disconnect; the
three dots forget it. NetworkManager stores the passwords, by default for all users of the computer.

### Hidden networks

Wi-Fi list > **Hidden network**. Enter the exact name (case-sensitive).

Privacy: the tablet broadcasts the names of saved hidden networks, as all devices do.

### Sign-in pages

Networks in hotels, trains and cafés: tap the connected network, then **Sign in**. Requires `xdg-open` (xdg-utils).

Automatic detection needs the connectivity check of NetworkManager; on Fedora, install
`NetworkManager-config-connectivity-fedora`.

### Work and school

For networks with a user name and password, such as eduroam. Choose how to verify the network:

| Option | Use |
|---|---|
| System certificates | Default. Needs the server name, such as `example.edu`; taken from `name@example.edu` if left empty |
| Certificate file | `.pem`, `.crt`, `.cer` or `.der` in your downloads folder. Adding the server name is safer |
| No check | **Unsafe: a fake network can get your password** |

Change **Usual sign-in** to PAP only if your organization requires it.

Networks that need a personal certificate: set them up with another program, such as `nmtui`. They then appear in the
list.

## Bluetooth

Tap **Bluetooth** to turn it on or off, or the arrow for the list of devices. The list searches while it is open. Tap a
device to pair and connect; the three dots forget it. Closing the panel cancels pairing.

Paired devices reconnect by themselves if they support it.

## Mobile data

Tap **Mobile data** to turn it on or off, or the arrow to choose a SIM card, enter its PIN or allow data roaming.
New connections created by tap-shell have roaming off by default.

If NetworkManager does not know the provider, set it up with `nmcli` or `nm-connection-editor`.

## Power menu

- **Tap:** Lock, Sleep.
- **Hold for 0.9 seconds:** Log out, Reboot, Power off. Log out ends tapwm.

To open it with the [power button](power.md#power-button): `power-button = "power-menu"`.
