# The settings app

tap-settings changes the [settings](settings.md) of tapwm, the [on-screen keyboard](keyboards.md) and
[tap-shell](tap-shell.md) with a finger, a mouse or a keyboard, so that you do not have to edit the
files. It also sets the wallpaper.

It is new. It has been tried for a short time on one tablet, and otherwise in a window on another desktop
and with simulated fingers.

## Open it

It comes with [the Fedora package](packaging.md), and is in the launcher as "tapwm Settings". If you
build tapwm yourself, [install it](install.md#starting-from-the-login-screen), or start it in a terminal
in tapwm, from the folder with the source:

```sh
./target/release/tap-settings
```

You can name a page to begin with, such as `tap-settings gestures`. `tap-settings --help` lists them.

## What it can change

The list on the left is sorted by the program that a page is about.

| Section | Page | What is on it |
|---|---|---|
| | Wallpaper and colors | The picture, whether it moves with the windows, whether the colors follow it, dark or light |
| Compositor (tapwm) | Gestures | What each swipe, pinch and tap does |
| | Gesture regions | Parts of the screen with gestures of their own |
| | Windows | Vertical split in portrait mode, the lines between and above windows, icons, names, buttons and blur in the overview, apps that always float |
| | Animations | Their speed, and how each looks |
| | Display | Rotation, scale, external monitors, showing touches |
| | Touchpad | Tapping, scrolling and speeds |
| | Power | Power profile, the power button, when to turn off the screen and sleep |
| | Programs | Terminal, launcher, and what starts along with tapwm |
| Shell (tap-shell) | Bar and notifications | Where slides start and how long they are, layout, icons, background blur, the clock, and which parts of tap-shell to use |
| | Shortcuts | Shortcuts on the bar, their keys, also for terminals and single apps, and their labels |
| On-screen keyboard (tapboard) | Typing | When it shows, holding keys, sliding on Space, word suggestions |
| | Size and theme | Height, side margins, split keyboard, style |
| | Languages | What it has letters and words for |
| Lock screen | Locking | When to lock, and which lock screen to use |

Most changes show at once. Those that wait for the next login say "Requires a new login".

A setting that differs from its default has a line on its left side and an arrow behind its name. Tap the
arrow to set just this one back. "Reset page to defaults" at the end of a page does it for all of them,
except for programs that start along with tapwm, apps that always float, languages, gestures in regions
and shortcuts that you named yourself in the file.

The X in the top right corner closes the app.

## Search

Tap "Search settings", or just start typing with a physical keyboard. What fits takes the place of the list.
Tap a result to open its page at that setting, which stands out until your next touch there. The results stay, so
that you can try the next one. Enter opens the first one, and Escape or the X in the field ends the search.

The search knows the names of settings, their descriptions and choices, what your gestures do, and other words
for many settings, such as "osk" for the on-screen keyboard. The start of a word is enough. For Wi-Fi, sound and
other things in the control panel, it says that they are there.

## Settings that cannot be used

A setting that does nothing at the moment is faded, and says why:

- The program that it is for is not installed. "On-screen keyboard" then says "Not installed" in the
  list, and its pages have a button that installs tapboard in a terminal. The button is only there if tap-settings
  came with [the Fedora package](packaging.md). If you built tapwm yourself, install the missing program the same way.
- It depends on another setting. "Split half width" needs "Split keyboard", for example.

A gesture for something that is not installed can still be changed.

The app looks for programs in your `PATH` and in its own folder, and for tap-shell and tapboard also where `startup` and
`on-screen-keyboard` in the settings of tapwm say. It does not notice if tap-shell is installed but not running.
With another on-screen keyboard than tapboard, "Show automatically" works, but not the settings of tapboard.

## Gesture regions

A region is a part of the screen with gestures of its own, such as a two-finger tap in the top right
corner that takes a screenshot. If a gesture is set for a region and for the edge or the whole screen,
the one of the region counts.

"Add region" puts one into the top right corner. Drag it on the small picture of the screen to move it, or
drag a side or a corner to resize it. Its place is kept in percent, so it stays in the same part when the
screen turns. Then add gestures to it. "Remove region" removes its gestures as well.

In a region with gestures for one or two fingers, tapwm has to wait for a moment to see whether a touch
is one of them. Apps get other touches there a little later. The bar of tap-shell has its own gestures,
so regions do not work on it.

## Shortcuts

The page "Shortcuts" is about the [shortcuts on the bar](tap-shell.md#shortcuts). Drag one by the two lines
at its left to move it. Tap it to change its keys or to remove it. A shortcut with a name, such as Copy,
can have other keys in terminals and in single apps, or none there.

"Custom keys…" under "Add shortcut" is for any other keys. Tap them on the pad: a single key such as F5 or X is
fine, and so are Ctrl, Alt, Shift and Super along with it. A key that is not on the pad can be named with
"Other key…". With a physical keyboard, you can also press a letter instead of tapping it.

Gestures can send the same shortcuts, on the pages "Gestures" and "Gesture regions": choose
"Send shortcut…". A [label at your fingers](controls.md#on-the-touchscreen) shows which one was sent.

## Apps that always float

"Add app" on the page "Windows" lists the apps with open windows first, then the other installed ones.
Some apps give their windows another name than their file has. If an app does not float after you added
it, open it, and add the entry with "(open)" behind its name.

## Your files stay yours

The app writes to the same files that you would edit, and only the line that you change. Comments and
everything else stay as they are (when you remove a region or gesture, a comment above it stays, too),
and you can go on editing them by hand. If a file has a mistake that keeps it from being read, the app
says so and does not touch it.

## Wallpaper

The app shows the pictures in your folder for pictures, and those that come with tapwm or your
distribution. It has no button to look elsewhere. For another place, put the path in the settings
file:

```toml
wallpaper = "~/Downloads/beach.jpg"
```

tapwm has `swaybg` show the picture, so install that. When you choose a picture in the app and there is a
`swaybg` command in your `startup` list, the app takes that out, as both would show one. If
a desktop shell such as Dux shows your wallpaper, keep choosing it there.

### Moving wallpaper

The wallpaper moves a little to the side as you go along your windows, like a landscape far behind them. You see it in the
overview, on Home and between windows. Each window further moves it a bit less, so it never runs out.

For this, the picture is a quarter wider than the screen. A picture with the shape of the screen is enlarged
for that, and loses some of its top and bottom. A wide one shows more of its sides instead. To keep the
wallpaper still, turn off "Moving wallpaper", or put this in the settings file:

```toml
moving-wallpaper = false
```

This also works with a `swaybg` of your own, and should work with other programs whose wallpaper takes no touches,
which was not tried. A background that does take touches, such as one with files on it, stays where it is. So may
the wallpaper of a desktop shell.

## Colors from the wallpaper

With [matugen](https://github.com/InioX/matugen) installed, the app can take the colors from the
picture, for tapwm, tap-shell, the on-screen keyboard and itself. It was tested with matugen 4.2. It
brings its own templates, so it needs none of the steps in [Colors from the wallpaper](colors.md), and it
does not run or change your own matugen settings. For the colors of other apps, keep using those.

This writes the three `colors.toml` files described there. When you turn it off, they are renamed to
`colors.toml.off`. Dark and light also asks apps to follow, with `gsettings`.

## Power profile

"Power saver", "Balanced" and "Performance" come from power-profiles-daemon or TuneD, whichever your
distribution has. The choice is theirs to keep, and is not in a settings file. With neither of them running, it is
faded.

## What it cannot do

- These are only in the files: commands for when the keyboard is attached or detached, X11 apps, the places of the keys on the on-screen
  keyboard and what its held keys offer, single colors, and the length and curve of each animation.
- Wi-Fi, Bluetooth, sound and brightness are in [the panel](tap-shell.md#the-panel) or up to other
  programs. So are users, printers, the time zone and the like.
- You cannot paste into its text fields.
- It is not made for screen readers.

## What it uses

On a pretend screen as large as that of a Surface it used about 8 MB while it was just open, and up to
about 50 MB for a moment with many pictures. It does not run at all while nothing happens, and
tapwm does not need it to be open. This has not been measured on a tablet.
