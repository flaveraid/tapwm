# Gestures and shortcuts

## On the touchscreen

| Gesture | Action |
|---|---|
| Three-finger swipe left or right | Move between windows |
| Three-finger swipe up | Put the window next to its neighbour, or back on its own |
| Hold three fingers still, with [tap-shell](tap-shell.md#three-fingers-on-the-windows) | Show previews of all windows. Slide the fingers to choose one |
| Drag the line between two windows, or its handle | Resize them |
| Drag the handle above a [floating window](floating-windows.md) | Move it |
| Drag the handle above a [picture-in-picture video](picture-in-picture.md) | Move it to another corner |
| Three-finger swipe down, or swipe in from the left edge | Show all windows at once, or go back |
| Four-finger pinch | Show all windows at once; spread four fingers to go back |
| Four-finger tap | Open a terminal (`foot`) |
| Four-finger swipe left or right | Move the window to the next [monitor](monitors.md), if there is one |
| Four-finger swipe up | Open the launcher (`fuzzel`) |
| Four-finger swipe down from the top edge | [Lock the screen](lock-screen.md) |
| Swipe up from the bottom edge | Open the launcher (`fuzzel`) |
| Two-finger swipe up from the bottom edge | Show or hide the on-screen keyboard |
| Tap outside the launcher | Close the launcher |
| Two-finger pinch on a [picture-in-picture video](picture-in-picture.md) | Make it larger or smaller |
| Any other one or two finger touch | Goes to the app |

To close a window, swipe it up in [the overview](#the-overview), or press Super+Q.

With [tap-shell](tap-shell.md#with-fingers), the bottom edge has other gestures, and a swipe down from
the top edge pulls down its [panel](tap-shell.md#the-panel).

These are the defaults. You can change the gestures in the [settings](settings.md). For example,
this makes three fingers down close the window, as it did up to version 0.3.0:

```toml
[[gesture]]
fingers = 3
swipe = "down"
action = "close-window"
```

A gesture can also press keys in the app in use, such as a two-finger tap in the bottom left corner that
pastes:

```toml
[[region]]
name = "bottom-left"
x = 0
y = 80
width = 20
height = 20

[[gesture]]
region = "bottom-left"
fingers = 2
tap = true
shortcut = "Paste"
```

`shortcut` is the name of one in the settings, which can have [other keys in terminals](tap-shell.md#shortcuts), or any
keys, such as `"F5"` or `"Ctrl+Shift+T"`.

A label above your fingers then shows for a second which shortcut it was and its keys, such as "Copy" and
"Ctrl+C". If nothing was sent, it has the color of the line between windows and says why, for example that
the app does not have this shortcut. It cannot tell what the app did with the keys, such as whether there was any text to copy. Gestures on a touchpad
have no label. This is new and was tested with simulated fingers, but not on a tablet yet.

## Two windows on the screen

Swipe up with three fingers to split the screen between a window and its neighbour, and again to undo
it. Drag the handle between them to resize them.

In landscape mode, they are side by side. In portrait mode, the split is vertical: one is above the
other. They change over when the screen turns, and keep their shares of it. To have them side by side
in portrait mode too, turn off "Vertical split in portrait mode" in
[the settings app](settings-app.md), or put this in the [settings](settings.md), above the first
line in square brackets:

```toml
vertical-split-in-portrait = false
```

The same goes for an [external monitor](monitors.md) in portrait mode. This is new, and has not been tried on
a tablet yet.

## On a keyboard

| Shortcut | Action |
|---|---|
| Super+Left, Super+Right | Move between windows |
| Super+Tab | Show all windows at once, or go back |
| Super+Return | Open a terminal |
| Super+D | Open the launcher, or the [search](tap-shell.md#search) of tap-shell if you set that |
| Super+C | Show or hide the [panel](tap-shell.md#the-panel) of tap-shell |
| Super+S | [Split the screen](#two-windows-on-the-screen) between two windows, or undo it |
| Super+F | Let the window float, or put it on the strip |
| Super+V | Send a [picture-in-picture video](picture-in-picture.md) to the next corner |
| Super+K | Show or hide the on-screen keyboard |
| Super+R | Turn the screen by a quarter, and keep it that way |
| Super+Shift+R | Keep the screen as it is, or let it turn with the tablet again |
| Super+M | Go to the next [monitor](monitors.md) |
| Super+Shift+M | Move the window to the next monitor |
| Super+P | Let monitors show the same as the tablet, or have their own windows |
| Super+Q | Close the window |
| Super+L | Lock the screen |
| Super+Shift+E | Quit |
| Ctrl+Alt+F1 to F12 | Switch virtual terminal |

The Super shortcuts also work on the on-screen keyboard: tap Super, then the other key. When
tapwm runs in a window, use Alt in place of Super.

`tapwm --help` lists the command-line options.

## The power button

A short press puts the tablet to sleep. You can choose something else in the
[settings app](settings-app.md), on the page "Power", or in the [settings](settings.md):

```toml
power-button = "sleep"
```

| Value | A short press |
|---|---|
| `"sleep"` | Puts the tablet to sleep. It [locks](lock-screen.md#sleep-and-closing-the-cover) before that, unless you turned that off |
| `"power-menu"` | Shows the [power menu](tap-shell.md#the-power-menu) of tap-shell. Without tap-shell, and on the lock screen, it puts the tablet to sleep |
| `"lock"` | Locks the screen, and leaves it on |
| `"screen-off"` | Turns the screen off without locking it. A touch or a key turns it on again |
| `"power-off"` | Powers the tablet off at once, without asking |
| `"nothing"` | Does nothing |

- While the screen is off, a press only turns it on. The press that wakes the tablet does nothing else
  either.
- It acts when you let go. If you hold it for two seconds or more, tapwm does nothing. Holding it for
  much longer usually forces a tablet off, which tapwm has no part in.
- This needs systemd-logind or elogind, which otherwise act on the button themselves. tapwm asks them to
  leave it alone while it runs, so `HandlePowerKey` in `logind.conf` does not count then. It still does on
  the login screen, on other virtual terminals and in other desktops.
- With only seatd, `"sleep"` and `"power-off"` do nothing. The others work, but tapwm cannot keep a
  program such as acpid from acting on the button as well.

This has been tried in a virtual machine with systemd, not on a tablet yet.

## While you do not use it

tapwm can lock, turn off the screen and put the tablet to sleep after some time without a touch, key or mouse
movement. All of it is off unless you set it, in the [settings app](settings-app.md) on the pages "Locking" and "Power", or in
minutes in the [settings](settings.md):

```toml
lock-after = 5
screen-off-after = 5
sleep-after = 15
```

- The screen turns off without locking, so set `lock-after` as well if it should. Before sleep it locks anyway,
  unless you turned that off.
- A video on the screen prevents all three, if its app asks for that.
- They apply on battery power and while charging.
- `sleep-after` needs systemd-logind or elogind.
- If a desktop shell or `swayidle` does the same for you, use only one of them.

## On a touchpad

Three and four finger swipes, pinches and holds work the same on a touchpad, except that pinching does
not resize a video. Swipes from an edge need the
touchscreen. A four-finger tap on a touchpad has to last about a fifth of a second.

## An empty screen, or Home

Move on past the last window for an empty screen. The next window opens there, and it goes away
when you move back.

## The overview

The windows follow your fingers when you pinch. Let go early and all goes back to how it was. If
you spread your fingers over a window, you go to that one.

The overview is the strip from further away. Slide it sideways, with a finger, the mouse wheel or a
touchpad, and it comes to rest with a window in the middle. Tap a window to go to it, or swipe it up
to close it. A tap beside the windows, or the swipe that opened it, goes to the one in the middle if
you moved the strip, or else back. The left and right
arrow keys choose a window, and Return or Escape goes to it.

To rearrange windows, hold one for a moment until it gets a little larger, or pull it down. Then drag
it to its new place, and the others make room. At the left or right side, the strip moves along. Two
windows that share the screen
move together, and dialogs come along with their window. All of this works with the mouse too.

The buttons below the windows do what otherwise takes a gesture or a menu:

- **Pair with next** has a window share the screen with the one after it.
- **Split apart** gives each of the two its own screen again.
- **Pin pair** puts both apps on [Home](tap-shell.md#pin-apps-groups-and-pairs), and **Unpin pair** takes them
  away from there. This needs tap-shell, and both apps have to be installed ones that it can find.

To hide them, set `buttons = false` in the table `[overview]` of the [settings](settings.md). With `blur = true`
there, the wallpaper is blurred while the overview is open. That is off by default, because it takes more work
of the graphics chip. How much battery this costs on a tablet has not been measured.

An [external monitor](monitors.md) has a part of the overview, to drag windows there and back.

Below each window are the icon of its app and its title. In the table `[overview]` of the
[settings](settings.md) you can turn either off, show the name of the app instead of the title,
and change their size and the icon theme. Some apps do not say which icon is theirs, and get a
general one or none.

## Show touches

For demos and recordings, tapwm can show a dot below every finger that touches the screen. This is
off by default. To turn it on, put this in the [settings](settings.md), above the first line in
square brackets. It takes effect when you save the file:

```toml
show-touches = true
```

The dots are also in screenshots, in recordings, and on monitors that mirror the tablet. They have
the colors of the handle between two windows while you drag it.

So that they do not give away what you type, there are none on on-screen keyboards or on the lock
screen. tapwm cannot tell when an app shows keys of its own, such as a number pad for a PIN, so
turn the dots off before you use one in a recording.
