# tapwm

A touch-first scrolling Wayland compositor for Linux tablets, built in Rust with [Smithay](https://github.com/Smithay/smithay). Each window fills the screen on a horizontal strip that scrolls sideways. You can put two windows side by side in split view, and dialogs float above them.

> **Warning:** `tapwm` is an early prototype. Check [Known issues](docs/known-issues.md) before relying on it every day.

## Quick start

### 1. Install

**Fedora 45 (Copr):**

```sh
sudo dnf copr enable flaveraid/tapwm fedora-45-x86_64
sudo dnf install tapwm tap-shell
```

Installing `tapwm` also installs `tapboard` (the on-screen keyboard) by default. `tap-shell` (which provides the bar, Home screen, control panel, and notifications) is optional, though the command above installs it too.

**Build from source:**

Install the dependencies for your distro from [docs/install.md](docs/install.md#from-source) (or see [Without systemd](docs/without-systemd.md)), then build:

```sh
cargo build --release
```

Run the `install` commands in [Add to the login screen](docs/install.md#add-to-the-login-screen) to copy the binaries, session entry, wallpaper, and `matugen` templates into place.

### 2. Generate the default configs

```sh
mkdir -p ~/.config/tapwm ~/.config/tap-shell ~/.config/tapboard
tapwm --print-config > ~/.config/tapwm/config.toml
tap-shell --print-config > ~/.config/tap-shell/config.toml
tapboard --print-config > ~/.config/tapboard/config.toml
```

### 3. Edit `~/.config/tapwm/config.toml`

Near the top of the file, enable `tap-shell` by changing `startup = []` to:

```toml
startup = ["tap-shell"]
```

If you want colors generated from your wallpaper with `matugen`, add these lines right below `startup`:

```toml
wallpaper = "/usr/share/tapwm/wallpaper.jpg"
wallpaper-program = "swaybg -m fill -i"
wallpaper-after = "matugen image --source-color-index 0"
```

> **Warning:** `matugen` 4 or newer stops to ask which color to pick unless you pass `--source-color-index 0`.

Save the file and check it for typos:

```sh
tapwm --check-config
```

### 4. Set up matugen (optional)

If you set `wallpaper-after` above, install `matugen` (on Fedora: `sudo dnf install matugen`) and create `~/.config/matugen/config.toml`:

```toml
[config]

[templates.tapwm]
input_path = "/usr/share/tapwm/matugen/tapwm.toml"
output_path = "~/.config/tapwm/colors.toml"

[templates.tapboard]
input_path = "/usr/share/tapwm/matugen/tapboard.toml"
output_path = "~/.config/tapboard/colors.toml"

[templates.tap-shell]
input_path = "/usr/share/tapwm/matugen/tap-shell.toml"
output_path = "~/.config/tap-shell/colors.toml"
```

See [Themes](docs/themes.md) for `foot`, `fuzzel`, `swaylock`, and GTK templates.

### 5. Log in

Log out and pick `tapwm` on the login screen.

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
- **Project:** [Known issues & roadmap](docs/known-issues.md) · [Wayland protocols](docs/protocols.md) · [Troubleshooting](docs/troubleshooting.md) · [Development](docs/development.md) · [Packaging](docs/packaging.md)

## License

[MIT](LICENSE), except:

- [tapboard fallback font](tapboard/assets/DejaVuSans-LICENSE.txt)
- [Default wallpaper](assets/README.md)
