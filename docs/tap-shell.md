# tap-shell

tap-shell is going to be a desktop shell made for touch, to go with tapwm. So far it is a gesture bar
at the bottom of the screen and a control panel that comes down from the top. It is a program of its
own, and you do not need it to use tapwm.

The bar is a map of the strip. There is a piece with an icon for each window, a wider one for the
window that you see, and one with a house for Home at the end, which has your apps. Two windows that share
the screen are two pieces that touch. With few windows, the bar is short.

It is new. It has been tried for a short time on one tablet, and otherwise with simulated fingers and a
few real apps.

## Try it

On Fedora 45, install [the package](packaging.md) with `sudo dnf install tap-shell`, and add it to
`startup` as below.

Elsewhere, `cargo build --release` builds it along with tapwm. Start it in a terminal in tapwm, from
the folder with the source:

```sh
./target/release/tap-shell
```

To keep it, [install that](install.md#starting-from-the-login-screen) and add it to `startup` in the
[settings of tapwm](settings.md), next to what is there already:

```toml
startup = ["tap-shell"]
```

There is a [lock screen](lock-screen.md#tap-lock) that goes with it. The wallpaper and so on are up to
[other programs](programs.md) or the [desktop shell](desktop-shells.md) that you use. If that has a bar or dock at the bottom as well, turn
that off. On a tablet, tap-shell has only been tried without another desktop shell so far.

tap-shell only works in tapwm, and in the version of tapwm that it was built with.

If you use [limits](limits.md), it does not run from a terminal, only from `startup`. It has to be
in `/usr/bin` or `/usr/local/bin`. For another place, add it to `/etc/tapwm/programs.toml`.

## With fingers

| On the bar | Action |
|---|---|
| Tap a piece | Go to that window. The house goes to Home, which has [your apps](#apps-and-search) |
| Flick left or right | Go one window on or back |
| Slide left or right | Move along the strip. The windows follow, and the one in the middle stays |
| Hold for half a second | Show previews of all windows, and a field to [search](#apps-and-search) |
| Swipe up | Show all windows at once |
| Swipe up with two fingers | Show or hide the on-screen keyboard |

These take the place of the gestures of tapwm at the bottom edge, along the whole width of the screen.

While the previews show, slide over them or tap one to go to a window. You can also swipe the
windows above them, or tap one. A tap beside the previews closes them.

### Three fingers on the windows

Hold three fingers still anywhere on the screen for 0.4 seconds to show the same previews. This works on a
touchpad too.

- Keep holding and slide left or right to move along the windows, then lift to go to the one in the
  middle.
- Lift without sliding, and the previews stay open, to tap one.

To turn this off or give it to four fingers, change "Hold" on the page "Gestures" of the
[settings app](settings-app.md). This is new, and has not been tried on a tablet yet.

### Room for the bar

Windows get smaller to make room for the bar while you use it, so it never covers them. Apps do not
notice this, only their picture shrinks.

A window whose app has an icon in the tray gets a button with three dots on its preview. It opens the
[menu of that app](#tray-icons).

## With a keyboard and mouse

While a keyboard is attached, the bar shows names as well. If there are too many windows for that,
only the active one has its name. Rest the mouse on a piece for a preview. Click that to go to the
window, or its cross to close the window. The mouse wheel moves from window to window.
The right button opens a menu to close the window, along with the [menu of its app](#tray-icons).

The time and the battery are at the end of the bar then. A click on them opens the panel. `clock` and
`hours` in the settings change or hide them. With `tablet-clock = true`, they also show without a keyboard,
in the corner next to the bar. They go away there while you slide on the bar.

## Apps and search

After the last window comes Home. It shows your apps, with those that you started last in the first row,
and a field to search. Tap an app to start it, swipe up and down to see all of them, and to the side to
go back to your windows. With a keyboard, just start typing there. Enter opens the first
match, and the arrow keys choose another.

The search field over the previews opens the same list above your windows, and finds these as well. Without
a keyboard, the on-screen keyboard comes along, and goes when you have chosen something.

To have it for Super+D and the gestures that open the launcher as well, set this in the
[settings of tapwm](settings.md):

```toml
launcher = "bar"
```

With `search = false` in the settings of tap-shell, Home stays empty, and the house and the
search field open the launcher of tapwm instead. Apps that run in a terminal open in `foot`, unless you
change `terminal`.

The search only looks at names, keywords and window titles, not at files or the web. There is no menu for an
app, for example to open a private window, and no way to hide or arrange apps. The last 30 apps that you
started are noted in `~/.local/state/tap-shell/recent-apps`.

## The panel

Swipe down from the top edge with one finger. The panel comes down where your finger is and follows
it. Push it back up, or tap beside it, to close it. With a keyboard, click on the clock or press
Super+C.

It has the time, the date and the battery, and what your computer has of these:

| | Needs |
|---|---|
| Brightness of the screen | A login through logind or elogind, or the right to write to the files in `/sys/class/backlight` |
| [Brightness of monitors](#brightness-and-volume) | `ddcutil`, and a monitor that supports DDC/CI |
| [Volume](#brightness-and-volume) of speakers and microphones | PipeWire, with `wpctl` from WirePlumber |
| [Wi-Fi](#wi-fi) | NetworkManager |
| [Bluetooth](#bluetooth) | BlueZ |
| [Mobile data](#mobile-data) | A modem, NetworkManager and ModemManager |
| [Airplane mode](#airplane-mode) | One of these three |
| Rotation lock | Nothing. It only shows without a keyboard |

| Settings button | The [settings app](settings-app.md) |
| [Power button](#the-power-menu) | systemd-logind or elogind, for some of it |

What is missing on your computer does not show.

Apps with a tray icon but no window are below that, under "Running in the background". Tap one to
open it, or hold it for its menu. At the end are the [notifications](#notifications).

Brightness, volume and turning Wi-Fi on and off have been tried on a Surface. Monitors, audio outputs,
mobile data, airplane mode and the power menu are new, and have only been tested with simulated devices.

### Brightness and volume

With an external monitor, the end of the brightness slider shows which screen it is for. Tap it to choose the
tablet, one of the monitors, or "All monitors" for the same brightness on all of them. Install `ddcutil` for
that. If a monitor is missing in the list, see what `ddcutil detect` says: some monitors have DDC/CI turned
off in their own menu, and your user has to be allowed to use `/dev/i2c-*`.

With several audio outputs, the end of the volume slider does the same for sound. The one that you choose
plays it from then on, and each has its own volume.

With a microphone, there is a slider for its volume below that. With several, its end chooses the one that apps
record from, unless an app has a setting of its own.

### Wi-Fi

A tap on "Wi-Fi" turns it on or off. The arrow next to it opens a list of the networks around you. Tap
one to connect. If it needs a password, a field for that comes up, with the on-screen keyboard if there is no
real one. The eye shows what you typed.

The three dots next to a network that you have used before let you forget it. A tap on the one that you are
connected to has that as well, and disconnects. If a password does not work, the network is not saved, and
another tap asks again.

NetworkManager keeps the passwords, as it does for other desktops, so networks that you saved there work here
too. If it lets you, it saves new ones for everyone who uses the computer.

What is missing: networks that hide their name, those that ask for a user name or a certificate, as many
companies and universities have, and the sign-in pages of hotels. Use another program for these, such as
`nmtui`. Once saved there, they show up here.

### Bluetooth

The arrow next to "Bluetooth" opens a list of your devices, and looks for new ones while it is open. Tap one to
pair and connect. Many devices only show up after you hold a button on them. If there is a number to compare or
to type, the panel says so. Closing the panel stops pairing.

If it does not work, the panel says why and what to do about it, as far as BlueZ tells. BlueZ cannot see
whether a device is connected to something else. If one is nearby but does not answer, that is the most likely
reason, so the panel calls it probable.

A device that you have paired connects by itself later on, if it can. The three dots next to it let you
forget it. Pairing only starts from here, not from the other device. Devices that do not tell their name are
not in the list.

Both lists work on a Surface Pro 7+. The reasons for failures have only been tested with simulated devices,
some of them with the real BlueZ in a virtual machine.

### Mobile data

A tap on "Mobile data" turns it on or off. While connected, it has the name of the network. The first time, the
panel sets up a connection, and NetworkManager looks up what your provider needs. If it does not know your
provider, set it up with another program, such as `nmcli` or `nm-connection-editor`.

The arrow next to it opens a list of your SIM cards. Tap one to use it. If a card needs its PIN, a field for
that comes up. "Data roaming" is off until you turn it on.

What is missing: downloading an eSIM, unlocking a card with its PUK, and text messages.

### Airplane mode

It turns off Wi-Fi, Bluetooth and mobile data. When you turn it off, those that were on before come back. You
can turn on each of them while it is on, such as Wi-Fi on a plane.

### The power menu

The power button of the panel has "Lock" and "Sleep", which take a tap, and "Log out", "Reboot" and "Power off",
which you have to press and hold for about a second. "Log out" ends tapwm. To open it with the power button of the
tablet, choose "Show power menu" in the [settings app](settings-app.md), on the page "Display".

## Notifications

A new one grows out of the piece of the window that it is from, and stays for eight seconds. Tap it to go
to that window, or push it aside. With a mouse, the right button does that. The piece keeps a dot
until you go to the window. Notifications from apps without a window come out of the middle of the bar, or
out of the clock.

Those that you did not deal with are in [the panel](#the-panel). Tap one to go to its window, or push it
aside to be done with it. "Do not disturb" keeps new ones there until you turn it off, or start
tap-shell again. Only those that an app calls critical show anyway.

Only one program can show notifications. If your desktop shell does, it keeps them, and the panel does not
have a list. tap-shell gives others five seconds at the start to be first, and takes over when they end. So
you have to turn them off in the other shell, if it lets you. `notifications = false` turns off those of
tap-shell.

What is missing: sounds, replying in the notification itself, and grouping. Buttons only show in the
bubble, not in the panel. When tap-shell ends, the list is gone. It has been tried with small test
programs, not yet with everyday apps.

## Tray icons

Apps like chat programs put an icon in the tray, with a menu. In tap-shell, that menu is on the
windows of the app instead, so that there is no second icon to look for. Apps without a window are in
the [panel](#the-panel). A dot on the piece of a window
means that its app wants you to look at it.

This has limits so far:

- Few apps ask for the dot. Many only change the picture of their icon, which does not show.
- An app says nothing about which windows go with its icon. tap-shell goes by the process and by names,
  and that will not always work.
- Old X11 apps that only know the tray of X11 do not show up.

It can run at the same time as another shell with a tray. Both show the same apps then. It has been
tried with small test apps made with GTK and Qt, not yet with everyday apps or next to a real shell.

To turn it off, set `tray = false` in the settings and start tap-shell again.

## Settings

[The settings app](settings-app.md) has most of them on the page "Bar and notifications".

They are in `~/.config/tap-shell/config.toml`, and most changes show at once. Start from the defaults,
which explain each setting:

```sh
mkdir -p ~/.config/tap-shell
./target/release/tap-shell --print-config > ~/.config/tap-shell/config.toml
```

Two of them are there to be tried out, to see what works best on a large tablet:

- `start-anywhere`: a slide can begin anywhere on the bottom edge, and the bar comes to your finger. It
  goes back to the middle a moment later.
- `short-slides`: about 9 mm on a Surface are enough for each window, instead of the width of a piece.

The colors can [follow the wallpaper](colors.md). Icons are painted in the same colors, unless you set
`icons = "color"`.

## What it uses

With three windows on a pretend screen as large as that of a Surface, and everything turned on, the program
used about 9 MB. That grew to 13 MB with the panel open and to 20 MB with the list of apps, and went back a few
seconds after use. The pictures that it shares with tapwm come on top: 1 MB each for the bar, 6 MB with
previews, and 9 MB for the list of apps, at most three at a time. They are gone when these close. The icons in the
list stay, so that it is whole at once the next time, which takes about 1 MB with 70 apps.

While nothing happens it does not run at all, except once a minute while a clock shows. None of this has been
measured on a tablet.
