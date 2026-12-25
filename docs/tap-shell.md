# tap-shell

tap-shell is going to be a desktop shell made for touch, to go with tapwm. So far it is one thing: a
gesture bar at the bottom of the screen. It is a program of its own, and you do not need it to use
tapwm.

The bar is a map of the strip. There is a piece with an icon for each window, a wider one for the
window that you see, and one with a plus for the empty screen at the end. Two windows side by side
are two pieces that touch.

It is new. It has been tried in memory with simulated fingers and a few real apps, not yet on a tablet.

## Try it

`cargo build --release` builds it along with tapwm. Start it in a terminal in tapwm, from the folder
with the source:

```sh
./target/release/tap-shell
```

To keep it, [install it](install.md#starting-from-the-login-screen) and add it to `startup` in the
[settings of tapwm](settings.md), next to what is there already:

```toml
startup = ["dms run", "tap-shell"]
```

It leaves the launcher, notifications and so on to [other programs](programs.md) or to the
[desktop shell](desktop-shells.md) that you use. If that has a bar or dock at the bottom as well, turn
that off. tap-shell only works in tapwm, and in the version of tapwm that it was built with.

If you use [limits](limits.md), it does not run from a terminal, only from `startup`. Add it to
`/etc/tapwm/programs.toml` with the path where you installed it, then log out and in again:

```toml
[[program]]
path = "/usr/local/bin/tap-shell"
may = ["panels", "windows"]
```

## With fingers

| On the bar | Action |
|---|---|
| Tap a piece | Go to that window. The plus goes to the empty screen and opens the launcher |
| Flick left or right | Go one window on or back |
| Slide left or right | Move along the strip. The windows follow, and the one in the middle stays |
| Hold for half a second | Show previews of all windows, and a field that opens the launcher |
| Swipe up | Show all windows at once |
| Swipe up with two fingers | Show or hide the on-screen keyboard |

These take the place of the gestures of tapwm at the bottom edge, along the whole width of the screen.

While the previews show, slide over them or tap one to go to a window. You can also swipe the
windows above them, or tap one. A tap beside the previews closes them.

Windows get smaller to make room for the bar while you use it, so it never covers them. Apps do not
notice this, only their picture shrinks.

## With a keyboard and mouse

While a keyboard is attached, the bar shows names as well. If there are too many windows for that,
only the active one has its name. Rest the mouse on a piece for a preview. Click that to go to the
window, or its cross to close the window. The mouse wheel moves from window to window.

## Settings

They are in `~/.config/tap-shell/config.toml`, and changes show at once. Start from the defaults,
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

In memory at the size of a Surface's screen, with three windows, the program used about 6 MB, 8 MB
after some use, and 12 MB while previews showed. The pictures of the bar that it shares with tapwm
come on top: 1 MB each, and 6 MB with previews, at most three at a time. While nothing happens, it
does not run at all. This has not been measured on a tablet.

## What is missing

A clock and battery, a tray for apps that run in the background, a panel to pull down from the top, notifications, and a
launcher of its own.
