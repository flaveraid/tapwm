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
| Tap a piece | Go to that window. The house goes to Home, which has [your apps](#home) |
| Flick left or right | Go one window on or back |
| Slide left or right | Move along the strip. The windows follow, and the one in the middle stays |
| Hold for half a second | Show previews of all windows, and a field to [search](#search) |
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
[settings app](settings-app.md). This is new, and has had little use on a tablet so far.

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

## See-through

With `blur = true`, or "Background blur" in the [settings app](settings-app.md), the bar and the panel let a little
of what is behind them through, blurred, so that text on them stays easy to read. It is off by default.
Menus, notifications and Home have solid colors.

The blur is only worked out anew when something behind it changes. A video behind the open panel does change all
the time, so the graphics chip has more to do then. Windows end above the bar, so they do not cause that work for it.
How much the battery notices has not been measured, and we do not know of anyone who has used it on a tablet yet.

## The keyboard button

The button with a keyboard, to the left of the time, shows or hides the [on-screen keyboard](keyboards.md). Without
the time, it is at the end of the bar. It does not change [when the keyboard comes up by itself](#auto-keyboard).
`keyboard-button = false` removes it. It also goes away while you slide on the bar without a keyboard attached.

## Shortcuts

At the left of the bar are Ctrl+C, Ctrl+V and Ctrl+Z. A tap on one sends these keys to the app in use, as
if they came from a keyboard. In a terminal, copy and paste send Ctrl+Shift+C and Ctrl+Shift+V instead,
as Ctrl+C would end what runs there. A shortcut that the app in use does not have is faint, such as undo in a
terminal.

[The settings app](settings-app.md#shortcuts) has a page to choose others, change their keys and their order. They
can be any keys, also single ones such as F5, Esc or a letter. In the file it looks like this:

```toml
shortcuts = ["Copy", "Paste", "Select all", "Esc", "Ctrl+Shift+T"]
```

Copy, Paste and Select all are names of shortcuts that tapwm knows. Their keys are in
[its settings](settings.md), and gestures can send them [as well](controls.md#on-the-touchscreen). If there
is little room, the bar shows names or icons instead of the keys. If there is not enough for those either,
the last ones are left out. They go away on Home.

This is new. It was tested with simulated fingers and a few terminals and test windows, but not on a
tablet yet. Some limits:

- A terminal is recognized by its `.desktop` file. One inside another app, such as in a code editor, gets the
  usual keys. You can give that app keys of its own.
- A shortcut presses the keys on the keyboard layout in use. If a key does not exist there, nothing happens.
- Keys that [tapwm itself uses](controls.md#on-a-keyboard), such as Super+Q, do what they do on a keyboard.

## Home

After the last window comes Home, with your apps. The large part on the left has what you have pinned, and
all apps below that. Recents on the right has the apps that you closed or started last and that have no window
now. Both scroll. Swipe to the side anywhere on Home to go back to your windows.

| On Home | Action |
|---|---|
| Tap an app | Start it |
| All apps, Categories | Go to the list of all apps, sorted by name or by category |
| Search, or type on a keyboard | [Search](#search) for an app |
| Hold an app | Drag it, or let go for a menu to pin or unpin it. The right mouse button opens the menu as well |

### Pin apps, groups and pairs

Hold an app for half a second and drag it to the pins. Dragging also changes their order, and a pin that you
drag away from the others is gone. The lower end of the screen says what happens when you let go. On another
pinned app, there is a choice:

- **Group** on the upper half makes one pin out of both. Drag more apps onto it to add them. Tap the group to
  open it, and tap its name to change that.
- **Pair** on the lower half adds a pin for both apps together. A tap on it opens them side by side. An app that
  has a window already is not started again. Its window moves there.

"Pin category" in the list of categories pins all apps of a category. It includes those that you install later.

To pin two windows that share the screen already, tap "Pin pair" below them in the
[overview](controls.md#the-overview), or open the menu of one of them on the bar and choose "Pin pair to Home".

What is pinned is in `~/.local/state/tap-shell/pinned.toml`, and the last 30 apps for Recents are in
`recent-apps` next to it.

### The fan

This opens an app with a single movement:

1. Press the area at the lower end of Home. The categories appear around your finger.
2. Slide to a category. Its apps appear around that.
3. Slide on to an app, and lift your finger.

Go back to where you started to choose another category. Lift your finger anywhere else to open nothing. The
order stays the same, so that you can learn the way to an app. Near the left or right edge of the screen, the
fan turns towards the middle.

A category with very many apps has several rows. If there is no room for all of them, the last ones are only in
the list and the search.

## Search

The search is on Home, and in the field over the previews. There it opens above your windows, and finds these
as well. Enter opens the first match, and the arrow keys choose another. Without a keyboard, the on-screen
keyboard comes along, and goes when you have chosen something.

To have it for Super+D and the gestures that open the launcher as well, set this in the
[settings of tapwm](settings.md):

```toml
launcher = "bar"
```

With `search = false` in the settings of tap-shell, Home stays empty, and the house and the
search field open the launcher of tapwm instead. Apps that run in a terminal open in `foot`, unless you
change `terminal`.

The search only looks at names, keywords and window titles, not at files or the web. There is no way to hide
apps, or to open a private window from here.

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
| [Auto keyboard](#auto-keyboard) | An [on-screen keyboard](keyboards.md). It only shows without a real one |
| [Power profile](#power-profile) | power-profiles-daemon or TuneD |
| Settings button | The [settings app](settings-app.md) |
| [Power button](#the-power-menu) | systemd-logind or elogind, for some of it |

What is missing on your computer does not show.

Apps with a tray icon but no window are below that, under "Running in the background". Tap one for what a
click on its icon does, or hold it for its menu. With a mouse or a touchpad, scrolling on an icon and the middle
button go to the app as well, so a volume icon can change the volume. The panel stays open, except when the app
opens a window or you choose something in its menu. At the end are the [notifications](#notifications).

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

#### Hidden networks

"Hidden network" at the end of the list joins one that does not show its name. Type the name exactly, as upper
and lower case count. Once it answers, it goes on like any other network. After that, your tablet calls for it by
name wherever you are, which others nearby can see. Every device does that for hidden networks.

#### Hotels, trains and cafés

Some networks want you to sign in on a page first. If you have just joined one from the panel, it says so by
itself. Otherwise, tap the network that you are connected to. "Sign in" there opens the page in your browser,
which takes `xdg-open` from xdg-utils.

NetworkManager finds out whether there is such a page. Fedora sets that up with the package
`NetworkManager-config-connectivity-fedora`. Without that, "Sign in" is there for every open network that you are
connected to. The panel does not tell you of such a page while it is closed.

#### Work and school

Networks that ask for an account take a user name and a password, as eduroam does. Before they get your password,
the panel wants to know how to tell the real network from one that only has the same name:

- **System certificates** is the usual way. It takes the name of the server that checks your account, such as
  `example.edu`. If your user name ends with `@example.edu`, that is used unless you type another one.
- **A certificate from your downloads**, if your school or company has one for you to download. Files that end
  with `.pem`, `.crt`, `.cer` or `.der` show up. The name of the server is optional then, but safer.
- **No check** also works with networks that you know nothing about, but anyone can set up a fake one and get your
  password.

"Usual sign-in" fits most networks. Tap it to change to PAP, if your school or company says so. If it does not
work, neither NetworkManager nor the panel can tell which part is wrong. What you typed is still there when you
tap the network again, until you close the panel.

What is missing: networks that take a certificate of your own instead of a password. Use another program for
these, such as `nmtui` or the installer of your school. Once saved there, they show up here.

All three have been tested with the real NetworkManager, but only with simulated networks: not in a hotel, nor
with a real school or company.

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

A tap on "Mobile data" turns it on or off. While connected, it has the name of the network, and its bars show how
strong the signal is. If the modem does not report that, all bars are lit. The first time, the
panel sets up a connection, and NetworkManager looks up what your provider needs. If it does not know your
provider, set it up with another program, such as `nmcli` or `nm-connection-editor`.

The arrow next to it opens a list of your SIM cards. Tap one to use it. If a card needs its PIN, a field for
that comes up. "Data roaming" is off until you turn it on.

What is missing: downloading an eSIM, unlocking a card with its PUK, and text messages.

### Airplane mode

It turns off Wi-Fi, Bluetooth and mobile data. When you turn it off, those that were on before come back. You
can turn on each of them while it is on, such as Wi-Fi on a plane.

### Auto keyboard

This is whether the on-screen keyboard comes up by itself. A tap turns that off, and the next one sets it back to
how it was. It changes "Show automatically" in the [settings app](settings-app.md), where you can choose when it
comes up. The gesture and the [button](#the-keyboard-button) for the keyboard always work.

### Power profile

It has the name of the profile in use. A tap goes to the next one: "Power saver", "Balanced" and "Performance", as
far as your computer has them. It works with power-profiles-daemon 0.21 on a computer without real profiles. TuneD
and a tablet have not been tried.

### The power menu

The power button of the panel has "Lock" and "Sleep", which take a tap, and "Log out", "Reboot" and "Power off",
which you have to press and hold for about a second. "Log out" ends tapwm. To open it with the power button of the
tablet, choose "Power menu" in the [settings app](settings-app.md), on the page "Power".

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

## Progress

The piece of a window fills from left to right as its app gets on with something, such as a build. Stripes mean
that something goes on, but nobody knows how far it is. If it ends while you are in another window, the piece
gets a dot until you go there. This is on unless you set `progress = false`, or turn off "Progress on bar items" in
the [settings app](settings-app.md).

### In a terminal

Terminals such as foot and Alacritty keep to themselves what programs tell them about their progress. The small
program `tap-progress`, which comes with tap-shell, passes it on. There are two ways to use it, in any terminal.

For a single command, put it in front:

```sh
tap-progress make
```

The piece has stripes until the command ends, or fills if the command tells how far it is.

For everything in a terminal, set it as the shell. It then starts your real one, which it finds in `$SHELL`, and the
piece only shows something while a program tells how far it is. In `~/.config/foot/foot.ini`, this goes above the
first line with `[`:

```ini
shell=tap-progress
```

In `~/.config/alacritty/alacritty.toml`, for Alacritty 0.14 or newer:

```toml
[terminal]
shell = "tap-progress"
```

Only new windows have it. To try it there without a long build:

```sh
for i in $(seq 0 5 100); do printf '\033]9;4;1;%s\033\\' $i; sleep 0.2; done; printf '\033]9;4;0\033\\'
```

Programs that tell how far they are include cargo and some of systemd. They use a sequence called OSC 9;4. Some
only do so in terminals that they know. tap-progress sets `TERM_FEATURES` for them, which recent versions of cargo
look at. For an older one, put this in `~/.cargo/config.toml`:

```toml
[term.progress]
term-integration = true
```

If anything is missing, such as D-Bus, tap-shell or a terminal, the command runs as it would without tap-progress.
Some limits:

- Ctrl+Z does nothing in a command with `tap-progress` in front. It works in a shell that tap-progress started.
- After something that ends without a word on another computer, over SSH, the piece can stay as it is until the next
  report, or until you leave SSH.
- Programs that detach from the terminal, such as tmux, do not get through.

### Other apps

Apps can tell docks how far they are with a signal that comes from Unity, and tap-shell understands that. From their
code, darktable, Shotcut and QGIS send it, but none of them has been tried. Downloads in browsers mostly do not show:
Firefox does not send it without an add-on, and Chrome only does in KDE and Unity.

The signal names an app, and not one of its windows. If it has several, tap-shell takes the one that is in use when it
begins.

## Tray icons

Apps like chat programs put an icon in the tray, with a menu. In tap-shell, that menu is on the
windows of the app instead, so that there is no second icon to look for. Apps without a window are in
the [panel](#the-panel). A dot on the piece of a window
means that its app wants you to look at it.

### Pin icons to the bar

To always see an icon, open the menu of its app and choose "Pin tray icon to bar". All pinned icons
share one pill to the left of the keyboard button, in desktop mode and in tablet mode. Tap an icon for
what a click on it does. Hold it, or use the right mouse button, for the menu of the app and to unpin it.

Pinned icons take up to a quarter of the width of the screen, which is eight on a Surface in landscape. If there are
more, the last ones do not show. An icon is only there while its app runs, and comes back in the same place. What is
pinned is in `~/.local/state/tap-shell/pinned-tray-icons`, one name in each line, which is also where to change the
order while tap-shell does not run.

### Older apps

Apps that only know the tray of X11 show up as well, such as many Java programs and older GTK ones. This needs
[`xwayland-satellite`](programs.md#x11-apps), as these apps do in general.

Only the app itself can show the menu of such an icon. So its menu in tap-shell has "Click the tray icon",
"Double-click the tray icon" and "Right-click the tray icon", and the app does the rest. Most open their menu with
the right button. Some limits:

- The app's own menu shows at the bottom of the screen if an X11 window is in use, otherwise in the middle, like a
  floating window. The same goes for other small windows of such apps, like the slider of a volume icon.
- A tap on a Wayland window or on the bar does not always close that menu. Choose something in it, or tap an X11
  window.
- The small messages that these apps can show next to their icon are left out.
- Apps made with GTK 3 use Wayland if they can, and have no such icon there. Some even crash. Start these with
  `GDK_BACKEND=x11` in front of the command.

It has been tried in a virtual screen with four older GTK programs (cbatticon, Parcellite, PNMixer and Volume Icon),
a small one of our own and a Java one, but not with Wine, and not on a tablet yet.

This has limits so far:

- Few apps ask for the dot. Many only change the picture of their icon, which does not show.
- An app says nothing about which windows go with its icon. tap-shell goes by the process and by names,
  and that will not always work.

It can run at the same time as another shell with a tray. Both show the same apps then, except for the older
ones, which can only be in one tray. It has been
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

The colors can [follow the wallpaper](colors.md). Icons of apps keep their own colors, unless
you set `icons = "themed"`, which paints them in those of the bar.

## What it uses

With three windows on a pretend screen as large as that of a Surface, and everything turned on, the program
used about 9 MB, and 13 MB with the panel open. Home with 80 apps took 41 MB while its list was moving, and 14 MB
a few seconds later. The pictures that it shares with tapwm come on top: 1 MB each for the bar, 6 MB with
previews, 9 MB for the search, and about 30 MB for Home, which fills the screen and has its lists on
surfaces of their own. While something changes, there can be up to three of each. Those of Home are
there from the last window on, so that it is ready for a swipe, and gone further to the left. The icons
of the apps stay, so that the list is whole at once the next time. That is part of the 14 MB.

While nothing happens it does not run at all, except once a minute while a clock shows. None of this has been
measured on a tablet.
