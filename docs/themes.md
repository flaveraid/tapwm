# Themes

Set a wallpaper program and run a color generator like [`matugen`](https://github.com/InioX/matugen) whenever the wallpaper changes. `tapwm`, `tap-shell`, and `tapboard` reload generated `colors.toml` files immediately.

```toml
# ~/.config/tapwm/config.toml
wallpaper = "~/Downloads/beach.jpg"
wallpaper-program = "swaybg -m fill -i"
wallpaper-after = "matugen image --source-color-index 0"
```

`tapwm` appends the `wallpaper` file path to the end of both `wallpaper-program` and `wallpaper-after`.

## Colors from the wallpaper

`wallpaper-after` runs at login and whenever `wallpaper` changes to a different file path.

> **Warning:** Two common traps:
> - **matugen 4 or newer** stops to ask which color to pick unless you pass `--source-color-index 0`.
> - **Same filename:** Overwriting the same image path does not re-run `wallpaper-after`.

- **Light theme:** Add `-m light` to `matugen` for `fuzzel`, `swaylock`, and GTK apps. The `tapwm`, `tapboard`, and `tap-shell` templates already include both dark and light palettes.

### matugen

On Fedora: `sudo dnf install matugen`. Add templates from `/usr/share/tapwm/matugen` to `~/.config/matugen/config.toml` (start a new file with `[config]`):

```toml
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

In all three programs, `colors.toml` overrides `[colors]` and `[light-colors]` from [config files](config-files.md).

### Other apps

Add the template to `~/.config/matugen/config.toml`, then include the generated file in each app once.

**`foot` 1.26 or newer** (applies to new windows):

```toml
[templates.foot]
input_path = "/usr/share/tapwm/matugen/foot.ini"
output_path = "~/.config/foot/colors.ini"
```

Add above the first `[section]` in `~/.config/foot/foot.ini`:

```ini
include=~/.config/foot/colors.ini
```

**`fuzzel`:**

```toml
[templates.fuzzel]
input_path = "/usr/share/tapwm/matugen/fuzzel.ini"
output_path = "~/.config/fuzzel/colors.ini"
```

Add above the first `[section]` in `~/.config/fuzzel/fuzzel.ini`:

```ini
include=~/.config/fuzzel/colors.ini
```

**`swaylock`:**

```toml
[templates.swaylock]
input_path = "/usr/share/tapwm/matugen/swaylock"
output_path = "~/.config/swaylock/colors"
```

Point `tapwm` at the generated file. Passing `-C` overrides `~/.config/swaylock/config`:

```toml
lock-command = "swaylock --indicator-idle-visible -C ~/.config/swaylock/colors"
```

**GTK apps** (libadwaita for GTK 4, `adw-gtk3` for GTK 3; restart apps to apply):

```toml
[templates.gtk3]
input_path = "/usr/share/tapwm/matugen/gtk.css"
output_path = "~/.config/gtk-3.0/colors.css"

[templates.gtk4]
input_path = "/usr/share/tapwm/matugen/gtk.css"
output_path = "~/.config/gtk-4.0/colors.css"
```

Add to the top of both `~/.config/gtk-3.0/gtk.css` and `~/.config/gtk-4.0/gtk.css`:

```css
@import "colors.css";
```

On Fedora, install `adw-gtk3-theme` for GTK 3 (use `adw-gtk3` instead of `adw-gtk3-dark` for light mode):

```sh
sudo dnf install adw-gtk3-theme
gsettings set org.gnome.desktop.interface gtk-theme adw-gtk3-dark
```

### Colors not updating

Run `matugen` manually to see errors or test with a fixed color:

```sh
matugen color hex "#3060c0" -m dark
```

If that works, check `wallpaper-after` errors in the [log](troubleshooting.md#logs).

## Dark and light mode

`tapwm`, `tap-shell`, and `tapboard` default to `theme = "auto"`, following `org.freedesktop.portal.Settings` (`org.freedesktop.appearance.color-scheme`). Without a portal, `auto` uses dark; if the portal reports `0` (no preference), it uses light to match GTK/GNOME.

Set `theme = "dark"` or `theme = "light"` in a program's config to pin it.
