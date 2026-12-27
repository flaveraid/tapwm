# Colors from the wallpaper

tapwm draws the line between windows with its handle, a line at the top of the active one of two
windows, which has the color of the handle, the frame in the overview and the background without
a wallpaper. Their colors are in the table `[colors]` of the settings file. The label for a
[shortcut that a gesture sent](controls.md#on-the-touchscreen) has the color of the frame, or that of the line
if nothing was sent.

They can also follow the wallpaper, and so can the on-screen keyboard, the bar of
[tap-shell](tap-shell.md) and its lock screen. Their colors then come from `colors.toml` in `~/.config/tapwm`,
`~/.config/tapboard` and `~/.config/tap-shell`, which
[matugen](https://github.com/InioX/matugen) or a desktop shell writes from the templates in
`assets/matugen`. These go on top of the settings files, and changes show at once. Delete them to
go back.

## With the settings app

[The settings app](settings-app.md#colors-from-the-wallpaper) can do this with one switch, if matugen
is installed. The rest of this page is for doing it yourself, or with a desktop shell.

## With matugen or Dux

For matugen and for Dux, which runs it, copy the templates from the folder with
the tapwm source:

```sh
mkdir -p ~/.config/matugen/templates ~/.config/tapwm ~/.config/tapboard ~/.config/tap-shell
cp assets/matugen/*.toml ~/.config/matugen/templates/
```

Then add this to `~/.config/matugen/config.toml`. If that file is new, begin it with a line
`[config]`.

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

In Dux, change the wallpaper or the theme once to have it write the colors. With one of its own
themes instead of the wallpaper's colors, tapwm and the keyboard get the colors of that theme.

## With Noctalia

Noctalia does not need matugen. Copy the templates to `~/.config/noctalia/templates/` and put the same
settings, with that directory in `input_path`, in `~/.config/noctalia/templates.toml`.
The tables are called `[theme.templates.user.tapwm]` and so on there. This has not been tried with
tap-shell yet.

## Dark and light

The colors of tapwm and tap-shell are those of the style, dark or light, that the wallpaper program or shell is set
to. The keyboard gets both and switches with the desktop.

## If the colors do not appear

If the color files do not appear, run matugen by hand. This makes tapwm and the
keyboard blue until the next change of wallpaper, or says what is wrong:

```sh
matugen color hex "#3060c0" -m dark
```

- If a template "doesn't exist", copy the templates as above. While one is missing, Dux may fail to
  write any colors.
- If this works and Dux still does not write them, turn on "Run user templates" under "Matugen
  templates" in the theme settings of Dux.
