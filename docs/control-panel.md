# Control panel

The control panel gives quick access to brightness, audio, Wi-Fi, Bluetooth, rotation lock, auto keyboard, power profiles, power actions, and [notifications](notifications.md). It requires [`tap-shell`](bar.md).

```toml
# ~/.config/tapwm/config.toml
power-button = "power-menu"
```

Open it by swiping down from the top edge, pressing `Super+C`, or tapping the clock on the bar. Push it back up or tap outside to close (when opened from the clock, or with `Super+C` in desktop mode, it opens beside the clock).

## Available controls

Each control appears only when its hardware and service exist:

| Control | Requires |
|---|---|
| [Brightness](#brightness) | `logind` or `elogind`, or write access to `/sys/class/backlight` (monitors need DDC/CI) |
| [Volume and microphone](#sound) | PipeWire with `pipewire-pulse`, or PulseAudio |
| [Wi-Fi](#wi-fi) | Wi-Fi hardware and NetworkManager |
| [Bluetooth](#bluetooth) | Bluetooth hardware and BlueZ |
| Do not disturb | `tap-shell` is handling notifications (not another daemon like `mako`) |
| Rotation lock | `tapwm`, with no physical keyboard attached |
| Auto keyboard | `tapwm`, an on-screen keyboard set, and no physical keyboard attached |
| [Power profile](power.md#power-profiles) | `power-profiles-daemon` or `TuneD` |
| [Power menu](#power-menu) | `tapwm` (Lock, Log out) and/or `logind`/`elogind` (Sleep, Reboot, Power off) |

**Auto keyboard** toggles whether the keyboard [shows automatically](on-screen-keyboard.md#when-it-shows).

## Brightness

The slider controls the built-in screen and stays in sync with hardware keys and other tools. Tap the arrow (shown when multiple screens support brightness) to pick an external monitor.

Monitors do not push brightness events, so `tap-shell` reads them each time the panel opens. A monitor is omitted if:

- **No DDC/CI:** DDC/CI is disabled in the monitor menu, or the monitor, dock, or adapter lacks support.
- **No `/dev/i2c-*` access:** `60-tap-shell.rules` grants this under `logind` or `elogind` after a restart. With `seatd` alone, grant access manually (e.g. an `i2c` group).

## Sound

Shows one slider for the active output and one for the microphone, synced with volume keys and other apps.

- **Mute:** Tap the icon to mute or unmute; dragging the slider also unmutes.
- **Switch devices:** Tap the arrow to pick another connected device (hidden if there is only one).

## Wi-Fi

Tap to toggle Wi-Fi. NetworkManager remembers the state across reboots and auto-connects to saved networks; use `nmtui` or another tool to join new networks.

| Label | Meaning |
|---|---|
| Network name | Connected |
| Not connected | On, not connected |
| Wi-Fi | Off |
| Wi-Fi blocked | Disabled by a hardware switch or firmware |
| Wi-Fi not allowed | User lacks permission to toggle |

## Bluetooth

Tap to toggle Bluetooth. BlueZ re-enables it after a restart unless `AutoEnable=false` is set in `/etc/bluetooth/main.conf`; use `bluetoothctl` to pair new devices.

> **Warning:** Turning Bluetooth off disconnects every device immediately, including Bluetooth keyboards and mice.

| Label | Meaning |
|---|---|
| Device name or count | Connected |
| Bluetooth | On with no devices, or off |
| Bluetooth (faded) | Blocked (e.g. airplane mode) or user lacks permission |

## Power menu

- **Tap:** Lock, Sleep.
- **Hold 0.9 s:** Log out (ends `tapwm`), Reboot, Power off.

To open it with the [power button](power.md#power-button), set `power-button = "power-menu"`.
