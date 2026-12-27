# tapwm

A touch-first scrolling Wayland compositor for Linux tablets, written in Rust on
[Smithay](https://github.com/Smithay/smithay). It is an early prototype.

Each window fills the screen, and windows sit side by side on a strip. Swipe left
or right with three fingers to move along it, or up to put two of them side by side, or one
above the other in portrait mode.
Dialogs and password prompts float over the window that they belong to.

## Try it

On Fedora 45, install [the package](docs/packaging.md), then log out and choose tapwm on the login
screen:

```sh
sudo dnf copr enable flaveraid/tapwm fedora-45-x86_64
sudo dnf install tapwm
```

Elsewhere, [install Rust and the libraries](docs/install.md#build), then build tapwm and open it as a
window on your desktop:

```sh
cargo build --release
./target/release/tapwm -e foot -e foot
```

To use it on a tablet, see [Install and run](docs/install.md#run-it-on-the-tablet).

## The main gestures

| Gesture | Action |
|---|---|
| Three-finger swipe left or right | Move between windows |
| Three-finger swipe up | Split the screen between two windows, or undo it |
| Three-finger swipe down, four-finger pinch, or swipe in from the left edge | Show all windows at once; swipe one up there to close it |
| Swipe up from the bottom edge | Open the launcher |
| Two-finger swipe up from the bottom edge | Show or hide the on-screen keyboard |

There are [more gestures and shortcuts](docs/controls.md), and you can
[change the gestures](docs/settings-app.md).

## Documentation

**Getting started**

- [Install and run](docs/install.md): build it, try it, and add it to the login screen
- [Fedora package](docs/packaging.md): install it, or make one yourself
- [Without systemd](docs/without-systemd.md): Alpine and Void
- [When something goes wrong](docs/troubleshooting.md): logs, and seeing what tapwm notices

**Using it**

- [Gestures and shortcuts](docs/controls.md), the power button, and showing touches in recordings
- [Floating windows](docs/floating-windows.md): which windows float, and how to change it
- [Picture-in-picture](docs/picture-in-picture.md): a video that stays in a corner
- [Keyboards](docs/keyboards.md): detaching, the on-screen keyboard and input methods
- [Turning the screen](docs/rotation.md)
- [External monitors](docs/monitors.md): windows of their own, or the same as the tablet
- [Lock screen](docs/lock-screen.md): read this before you rely on it

**Making it yours**

- [The settings app](docs/settings-app.md): settings, gestures and the wallpaper, without editing files
- [Settings](docs/settings.md): the files behind it
- [Colors from the wallpaper](docs/colors.md)
- [Animations](docs/animations.md)
- [Desktop shells](docs/desktop-shells.md): Noctalia and Dux
- [tap-shell](docs/tap-shell.md): a gesture bar that is a map of your windows, new and unfinished, with a
  [lock screen](docs/lock-screen.md#tap-lock) to match
- [Programs to use with tapwm](docs/programs.md): wallpaper, notifications, X11 apps, file pickers

**Security**

- [What apps may do](docs/app-permissions.md), and what tapwm does not protect against
- [Limits for other programs](docs/limits.md): optional and experimental

**Working on tapwm**

- [Development](docs/development.md): the code, the tests and the protocols
- [tapboard](tapboard/README.md), the on-screen keyboard

## Roadmap

In no particular order:

- tap-shell, a desktop shell made for touch. The first version has a gesture bar with shortcuts such as
  copy and paste and the progress of builds, a control panel to pull down, notifications, tray icons,
  a list of apps with a search and a lock screen. It still needs a lot of use on real tablets
- Blurring what is behind see-through panels

## License

[MIT](LICENSE). The font and the word lists in tapboard and the wallpaper have their own terms, in
[tapboard/assets](tapboard/assets/DejaVuSans-LICENSE.txt),
[tapboard/assets/words](tapboard/assets/words/LICENSE.md) and
[assets](assets/README.md).
