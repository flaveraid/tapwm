# External monitors

Plug in a monitor, and it gets a strip of windows of its own. Or let it show the same as the
tablet.

This is new. Moving windows to a monitor and back, mirroring, and unplugging have been tried with
one real monitor on a Surface. The rest has only been tried in tests and in a virtual machine.

## Its own windows

One screen at a time is in use: the one that you last touched or clicked. It has the keyboard,
and new windows open there. Super+M goes to the next screen.

There are four ways to move a window to another screen:

- **With a gesture:** swipe left or right with four fingers to move the window to the next screen
  and go there too. Both directions do the same, wherever the monitor is. On the touchscreen this
  always takes the window on the tablet. On a touchpad it takes the window in use, so another
  swipe brings it back.
- **In the overview:** swipe in from the left edge, or down with three fingers. The monitor has a part of it, at
  the side where the monitor is, with its windows in it. Hold a window for a moment to
  drag it there, or drag one back. A tap on a window goes to it, and a tap beside them goes to the monitor.
- **With the keyboard:** Super+Shift+M does the same as swiping on a touchpad.
- **With the mouse:** in the overview, hold a window and drag it to that same part, or across the edge of
  the screen.

Two windows that share the screen move together in the overview, while the swipe and Super+Shift+M take only
the one in use. Dialogs come along with their window. A [picture-in-picture](picture-in-picture.md) video
that you touched last goes instead of a window with the swipe and Super+Shift+M. It is not in the
overview.

When you unplug a monitor, its windows go to the end of the tablet's strip. They return when you
plug it in again, for as long as tapwm runs. Monitors are told apart by the name that they
give, so two of the same model can get each other's windows.

The on-screen keyboard always shows on the tablet, and types into the window in use on any screen.

## The same as the tablet

Super+P lets all monitors mirror the tablet, and gives them their own windows again when you
press it once more. The picture is as large as fits, with black beside it if the monitor has
another shape. Apps do not know about a monitor that mirrors.

## Settings

```toml
[monitors]
mode = "extend"       # or "mirror"
position = "right"    # which side of the tablet they are on: "left", "right", "above" or "below"
scale = 1.5           # leave it out to have it chosen to suit each monitor
```

`position` decides where the mouse crosses over, and the side for the monitor in the overview.
With more than one monitor, they go one after the other on that side.

For gestures, there are the actions `next-monitor`, `move-to-monitor` and `mirror`. For example,
this makes four fingers to the left go to the next screen without taking a window along:

```toml
[[gesture]]
fingers = 4
swipe = "left"
action = "next-monitor"
```

## What does not work yet

- Each monitor uses the resolution and refresh rate that it prefers. There is no way to choose.
- Display settings of a shell can change the scale and rotation of a monitor, but not its place.
- Monitors on a second graphics card, which some docks have, are not used.
- All screens turn off and on together. Closing the cover locks and turns off all of them, so
  you cannot work on a monitor with the tablet closed.
- Touching a monitor that has a touchscreen acts on the tablet's screen instead.
