# Gestures and shortcuts

## On the touchscreen

| Gesture | Action |
|---|---|
| Three-finger swipe left or right | Move between windows |
| Three-finger swipe down | Close the window |
| Three-finger swipe up | Put the window next to its neighbour, or back on its own |
| Drag the line between two windows, or its handle | Resize them |
| Drag the handle above a [floating window](floating-windows.md) | Move it |
| Drag the handle above a [picture-in-picture video](picture-in-picture.md) | Move it to another corner |
| Swipe in from the left edge | Show all windows at once, or go back |
| Four-finger tap | Open a terminal (`foot`) |
| Four-finger swipe up | Open the launcher (`fuzzel`) |
| Four-finger swipe down from the top edge | Lock the screen (`swaylock`) |
| Swipe up from the bottom edge | Open the launcher (`fuzzel`) |
| Two-finger swipe up from the bottom edge | Show or hide the on-screen keyboard |
| Tap outside the launcher | Close the launcher |
| Any other one or two finger touch | Goes to the app |

These are the defaults. You can change the gestures in the [settings](settings.md).

## On a keyboard

| Shortcut | Action |
|---|---|
| Super+Left, Super+Right | Move between windows |
| Super+Tab | Show all windows at once, or go back |
| Super+Return | Open a terminal |
| Super+D | Open the launcher |
| Super+S | Put two windows side by side, or undo it |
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

## On a touchpad

Three and four finger swipes work the same on a touchpad. Swipes from an edge need the
touchscreen, so with a touchpad use Super+Tab for the overview. A four-finger tap on a
touchpad has to last about a fifth of a second.

## An empty screen

Move on past the last window for an empty screen. The next window opens there, and it goes away
when you move back.

## The overview

In the overview of all windows, tap one to go to it, or swipe it up to close it. A tap
beside the windows, or another swipe from the left edge, goes back. The left and right
arrow keys choose a window, and Return or Escape goes to it.

To rearrange windows, drag one sideways or down to its new place, and the others make room. To
drag it up, hold it for a moment first, until it gets a little larger. Two windows side by side
move together, and dialogs come along with their window. All of this works with the mouse too.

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
