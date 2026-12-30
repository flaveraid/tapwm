# Themes

## Wallpaper

Set the file and the program that shows it in `~/.config/tapwm/config.toml`:

```toml
wallpaper = "~/Downloads/beach.jpg"
wallpaper-program = "swaybg -m fill -i"   # the file is added at the end
```

## Colors from the wallpaper

`wallpaper-after` is a command that runs at login and whenever `wallpaper` names another file. The file is added
at the end. With a program that makes colors from a picture, such as [matugen](https://github.com/InioX/matugen),
everything follows the wallpaper:

```toml
wallpaper-after = "matugen image"
```

- **matugen 4 or newer** needs `matugen image --source-color-index 0`, or it stops to ask which color to use.
- **Light theme:** add `-m light` for fuzzel, swaylock and GTK apps. The other templates contain both themes.
- **Same file name:** saving another picture under the same name does not run it.

### matugen

On Fedora: `sudo dnf install matugen`. It fills in templates, which tapwm installs in `/usr/share/tapwm/matugen`.
List the ones you want in `~/.config/matugen/config.toml`. A new file has to begin with a line `[config]`.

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

These three apply immediately. In them, `colors.toml` overrides `[colors]` and `[light-colors]` in the
[config files](config-files.md).

### Other apps

Each needs an entry in the same file, and a line in its own settings, once.

**foot** 1.26 or newer. New windows get the colors; open ones keep theirs.

```toml
[templates.foot]
input_path = "/usr/share/tapwm/matugen/foot.ini"
output_path = "~/.config/foot/colors.ini"
```

In `~/.config/foot/foot.ini`, above the first line in square brackets:

```ini
include=~/.config/foot/colors.ini
```

**fuzzel**

```toml
[templates.fuzzel]
input_path = "/usr/share/tapwm/matugen/fuzzel.ini"
output_path = "~/.config/fuzzel/colors.ini"
```

In `~/.config/fuzzel/fuzzel.ini`, above the first line in square brackets:

```ini
include=~/.config/fuzzel/colors.ini
```

**swaylock**

```toml
[templates.swaylock]
input_path = "/usr/share/tapwm/matugen/swaylock"
output_path = "~/.config/swaylock/colors"
```

In `~/.config/tapwm/config.toml`. swaylock then reads this file instead of `~/.config/swaylock/config`:

```toml
lock-command = "swaylock --indicator-idle-visible -C ~/.config/swaylock/colors"
```

**GTK apps.** GTK 4 apps follow if they use libadwaita, GTK 3 apps if they use the `adw-gtk3` theme. Apps show new
colors after a restart.

```toml
[templates.gtk3]
input_path = "/usr/share/tapwm/matugen/gtk.css"
output_path = "~/.config/gtk-3.0/colors.css"

[templates.gtk4]
input_path = "/usr/share/tapwm/matugen/gtk.css"
output_path = "~/.config/gtk-4.0/colors.css"
```

At the top of both `~/.config/gtk-3.0/gtk.css` and `~/.config/gtk-4.0/gtk.css`:

```css
@import "colors.css";
```

For GTK 3, on Fedora (`adw-gtk3` instead of `adw-gtk3-dark` with a light theme):

```sh
sudo dnf install adw-gtk3-theme
gsettings set org.gnome.desktop.interface gtk-theme adw-gtk3-dark
```

### No colors

Run matugen by hand. It prints errors, or turns everything in its list blue until the next wallpaper change:

```sh
matugen color hex "#3060c0" -m dark
```

If that works, look for errors of `wallpaper-after` in the [log](troubleshooting.md).

## Dark and light

tapwm, tap-shell and tapboard default to neutral dark and light palettes with `theme = "auto"`, following
the desktop settings portal (`org.freedesktop.portal.Settings`, `org.freedesktop.appearance.color-scheme`). Without a
portal, `auto` uses dark; if the portal reports `0` (no preference), it uses light to match GTK/GNOME. Set
`theme = "dark"` or `theme = "light"` in a program's config to pin it.
