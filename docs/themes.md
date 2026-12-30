# Themes

## Wallpaper

Set the file and the program that shows it in `~/.config/tapwm/config.toml`:

```toml
wallpaper = "~/Downloads/beach.jpg"
wallpaper-program = "swaybg -m fill -i"   # the file is added at the end
```

## Colors from the wallpaper

`colors.toml` overrides `[colors]` and `[light-colors]` in the [config files](config-files.md). Changes apply
immediately.

### matugen

For [matugen](https://github.com/InioX/matugen). From the source folder:

```sh
mkdir -p ~/.config/matugen/templates ~/.config/tapwm ~/.config/tapboard ~/.config/tap-shell
cp assets/matugen/tapwm.toml tapui/assets/matugen/tap-shell.toml tapboard/assets/matugen/tapboard.toml ~/.config/matugen/templates/
```

Add this to `~/.config/matugen/config.toml`. A new file has to begin with a line `[config]`.

```toml
[templates.tapwm]
input_path = "~/.config/matugen/templates/tapwm.toml"
output_path = "~/.config/tapwm/colors.toml"

[templates.tapboard]
input_path = "~/.config/matugen/templates/tapboard.toml"
output_path = "~/.config/tapboard/colors.toml"

[templates.tap-shell]
input_path = "~/.config/matugen/templates/tap-shell.toml"
output_path = "~/.config/tap-shell/colors.toml"
```

### No colors

Run matugen by hand. It prints errors, or turns tapwm and the keyboard blue until the next wallpaper change:

```sh
matugen color hex "#3060c0" -m dark
```

- **A template "doesn't exist":** copy the templates again.

## Dark and light

tapwm, tap-shell and tapboard default to neutral dark and light palettes with `theme = "auto"`, following
the desktop settings portal (`org.freedesktop.portal.Settings`, `org.freedesktop.appearance.color-scheme`). Without a
portal, `auto` uses dark; if the portal reports `0` (no preference), it uses light to match GTK/GNOME. Set
`theme = "dark"` or `theme = "light"` in a program's config to pin it.
