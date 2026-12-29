# tapwm

A touch-first scrolling Wayland compositor for Linux tablets, written in Rust with
[Smithay](https://github.com/Smithay/smithay). Early prototype: see [Known issues](docs/known-issues.md).

- Each window fills the screen, on a strip that scrolls sideways.
- Two windows can share the screen. Dialogs float.
- Optional shell, on-screen keyboard, lock screen and settings app, all made for touch.

## Install

Fedora 45:

```sh
sudo dnf copr enable flaveraid/tapwm fedora-45-x86_64
sudo dnf install tapwm tap-shell
```

Log out and choose tapwm on the login screen. To start the shell, [add it to `startup`](docs/bar.md#setup).

Other distributions: [build from source](docs/install.md#from-source).

## Main gestures

| Gesture | Action |
|---|---|
| Three-finger swipe left or right | Move between windows |
| Three-finger swipe up | Split the screen, or undo it |
| Three-finger swipe down | Overview |
| Swipe up from the bottom edge | Launcher, or the overview with the shell |
| Two-finger swipe up from the bottom edge | On-screen keyboard |

[All gestures and shortcuts](docs/controls.md)

## Documentation

**Install:** [Fedora](docs/install.md#fedora) · [From source](docs/install.md#from-source) ·
[Without systemd](docs/without-systemd.md)

**Compositor:** [Gestures and shortcuts](docs/controls.md) · [Windows](docs/windows.md) ·
[Overview](docs/overview.md) · [Displays](docs/displays.md) · [Power](docs/power.md)

**Shell:** [Bar](docs/bar.md) · [Home](docs/home.md) · [Control panel](docs/control-panel.md) ·
[Notifications](docs/notifications.md) · [Tray](docs/tray.md)

**Keyboard:** [On-screen keyboard](docs/on-screen-keyboard.md) · [tapboard](tapboard/README.md) ·
[Input methods](docs/input-methods.md)

**Lock screen:** [Lock screen](docs/lock-screen.md)

**Configuration:** [Settings app](docs/settings-app.md) · [Config files](docs/config-files.md) ·
[Themes](docs/themes.md) · [Other programs](docs/programs.md)

**Security:** [App permissions](docs/app-permissions.md) · [Program limits](docs/limits.md)

**Project:** [Known issues](docs/known-issues.md) · [Roadmap](docs/roadmap.md) ·
[Troubleshooting](docs/troubleshooting.md) · [Profiling](docs/profiling.md) ·
[Development](docs/development.md) · [Packaging](docs/packaging.md)

## License

[MIT](LICENSE), except:

- [Font of tapboard](tapboard/assets/DejaVuSans-LICENSE.txt)
- [Word lists of tapboard](tap-keyboard/assets/words/LICENSE.md)
- [Wallpaper](assets/README.md)
