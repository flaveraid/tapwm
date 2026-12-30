# Themes

## Wallpaper

[Settings](settings-app.md) > **Wallpaper and colors** lists your pictures folder and installed wallpapers. Change
**Pictures folder** there to browse for another folder, or set it in `tapwm/config.toml`:

```toml
wallpaper-folder = "~/Wallpapers"
```

For a single file outside that folder:

```toml
wallpaper = "~/Downloads/beach.jpg"
```

tap-shell shows it when running (it is not in the default `startup`). To change it, use **Wallpaper program** on the same
page, or the config file:

```toml
wallpaper-program = "swaybg -m fill -i"   # the file is added at the end
```

If a desktop shell shows the wallpaper, choose it there and leave `wallpaper` empty.

The wallpaper moves sideways with the windows and is made a quarter wider for this. To turn it off:

```toml
moving-wallpaper = false
```

## Colors from the wallpaper

Colors from wallpaper are off by default. With [matugen](https://github.com/InioX/matugen) installed and a wallpaper
chosen, turn on **Colors from wallpaper** in Settings. This writes `colors.toml` with both `[colors]` (dark) and
`[light-colors]` (light) for tapwm, tap-shell and tapboard (not tap-lock). It does not change your matugen settings.
Turning it off renames the files to `colors.toml.off`.

`colors.toml` overrides `[colors]` and `[light-colors]` in the [config files](config-files.md). Changes apply
immediately, except in tap-lock, which reads its `colors.toml` on the next lock.

### matugen or Dux

For your own matugen setup, or Dux, which uses it. From the source folder:

```sh
mkdir -p ~/.config/matugen/templates ~/.config/tapwm ~/.config/tapboard ~/.config/tap-shell
cp assets/matugen/tapwm.toml tapui/assets/matugen/tap-shell.toml tapboard/assets/matugen/tapboard.toml ~/.config/matugen/templates/
```

There is no matugen template for tap-lock; `tap-shell.toml` sets `outline` and `[light-colors]`, which tap-lock
rejects.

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

In Dux, change the wallpaper or theme once.

### Noctalia

Does not need matugen. Copy the templates to `~/.config/noctalia/templates/`. Put the settings above in
`~/.config/noctalia/templates.toml`, with that folder in `input_path` and tables named
`[theme.templates.user.tapwm]` and so on.

### No colors

Run matugen by hand. It prints errors, or turns tapwm and the keyboard blue until the next wallpaper change:

```sh
matugen color hex "#3060c0" -m dark
```

- **A template "doesn't exist":** copy the templates again. One missing template can stop Dux from writing any colors.
- **Works by hand, but not in Dux:** turn on **Run user templates** in the theme settings of Dux.

## Dark and light

tapwm, tap-shell, tap-settings and tapboard default to neutral dark and light palettes with `theme = "auto"`, following
the desktop settings portal (`org.freedesktop.portal.Settings`, `org.freedesktop.appearance.color-scheme`). Without a
portal, `auto` uses dark; if the portal reports `0` (no preference), it uses light to match GTK/GNOME. Set
`theme = "dark"` or `theme = "light"` in a program's config to pin it.

**Theme** in Settings changes the desktop color scheme via `gsettings` even when **Colors from wallpaper** is off.
tap-lock stays free of `zbus` and uses a static neutral dark palette (editable in `~/.config/tap-lock/config.toml` or
`colors.toml`).
