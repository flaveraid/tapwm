# tapwm

A touch-first scrolling Wayland compositor for Linux tablets, built in Rust with [Smithay](https://github.com/Smithay/smithay). Windows sit full-screen on a horizontal strip, with split view for pairs and floating dialogs on top.

> **Warning:** Early prototype. Check [Known issues](docs/known-issues.md) before relying on it daily.

## Install

On Fedora 45:

```sh
sudo dnf copr enable flaveraid/tapwm fedora-45-x86_64
sudo dnf install tapwm tap-shell
```

Log out and pick `tapwm` on the login screen. To start `tap-shell` automatically, [add it to `startup`](docs/bar.md#setup).

- **What's included:** `tapwm` (compositor) and `tapboard` (on-screen keyboard) install together by default. `tap-shell` (bar, Home, control panel, notifications) is optional.
- **Other distros:** [Build from source](docs/install.md#from-source) or see [Without systemd](docs/without-systemd.md).

## Main gestures

| Gesture | Action |
|---|---|
| Three-finger swipe left or right | Move between windows |
| Three-finger swipe up | Split the screen, or undo it |
| Three-finger swipe down | Open the overview |
| Swipe up from the bottom edge | Open the launcher |
| Two-finger swipe up from the bottom edge | Show or hide the on-screen keyboard |

See [all gestures and shortcuts](docs/controls.md).

## Documentation

- **Install:** [Fedora](docs/install.md#fedora) · [From source](docs/install.md#from-source) · [Without systemd](docs/without-systemd.md)
- **Compositor:** [Gestures and shortcuts](docs/controls.md) · [Windows](docs/windows.md) · [Overview](docs/overview.md) · [Displays](docs/displays.md) · [Power](docs/power.md)
- **Shell:** [Bar](docs/bar.md) · [Home](docs/home.md) · [Control panel](docs/control-panel.md) · [Notifications](docs/notifications.md)
- **Keyboard:** [On-screen keyboard](docs/on-screen-keyboard.md) · [Input methods](docs/on-screen-keyboard.md#input-methods) · [tapboard](tapboard/README.md)
- **Configuration:** [Config files](docs/config-files.md) · [Themes](docs/themes.md) · [Other programs](docs/programs.md)
- **Security:** [App permissions](docs/app-permissions.md)
- **Project:** [Known issues & roadmap](docs/known-issues.md) · [Troubleshooting](docs/troubleshooting.md) · [Development](docs/development.md) · [Packaging](docs/packaging.md)

## License

[MIT](LICENSE), except:

- [tapboard fallback font](tapboard/assets/DejaVuSans-LICENSE.txt)
- [Default wallpaper](assets/README.md)
