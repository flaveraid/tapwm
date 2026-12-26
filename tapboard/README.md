# tapboard

An on-screen keyboard for Wayland, written in Rust. It is the default on-screen
keyboard of [tapwm](../README.md) but does not depend on it.

It works on compositors that have the layer-shell and virtual-keyboard protocols, and
has been tested on tapwm and Sway. Hyprland, niri, river and labwc have both protocols
too. It does not work on GNOME, which lacks them.

It looks like [tap-shell](../docs/tap-shell.md), but does not need that either.

## Build and run

It needs only Rust to build:

```sh
cargo build --release -p tapboard
./target/release/tapboard
```

tapwm shows and hides it by itself. On other compositors, bind a key or button to
`tapboard --toggle`. For example, in Sway:

```
bindsym $mod+k exec tapboard --toggle
```

## Keys

- Tap Shift for one capital, or twice to lock it, which adds a line below its arrow. Tap Ctrl, Alt or Super to combine it
  with the next key. All of them can also be held while you type with another finger.
- Hold a key to repeat it.
- `{&=` switches between letters and symbols.
- The last key, which points down, closes the keyboard.

The keys use the sans-serif font of your system.

## Settings

The height, side margins, theme, colors and both layouts are set in `~/.config/tapboard/config.toml`. Start
from the defaults, which explain every setting:

```sh
mkdir -p ~/.config/tapboard
./target/release/tapboard --print-config > ~/.config/tapboard/config.toml
```

It follows the desktop between dark and light, and switches while it is showing. This needs
xdg-desktop-portal, which desktop shells and GNOME tell about their style. Without it, the
keyboard is dark. Set `theme` to `"dark"` or `"light"` to choose one yourself.

Four colors are enough: `key`, `text`, `active` and `active-text`. The others are made from them, in
the same way as in tap-shell, unless you set them.

A new height, margin, theme or colors show at once. New layouts wait until the next start. With tapwm, the
[settings app](../docs/settings-app.md) can change the height, the side margins and the theme.

The side margins are empty space at the left and at the right of the keys. Touches there do nothing,
so you can hold the tablet by its sides.

### Colors from the wallpaper

The colors can also come from `~/.config/tapboard/colors.toml`, which goes on top of the settings
file. [matugen](https://github.com/InioX/matugen) can write it with the template
`../assets/matugen/tapboard.toml`, for dark and light. Copy that to
`~/.config/matugen/templates/` and add this to `~/.config/matugen/config.toml`:

```toml
[templates.tapboard]
input_path = "~/.config/matugen/templates/tapboard.toml"
output_path = "~/.config/tapboard/colors.toml"
```

If you copied the template of version 0.3.0 or older, copy it again. The old one still works, but
its colors differ from those of tap-shell. A settings file made from the old defaults keeps the old
colors as well, until you take its color tables out.

[tapwm's page on colors](../docs/colors.md) has the steps for desktop shells.

## Not there yet

- Layouts other than US
- Word suggestions, autocorrect and swipe typing

Showing up by itself for text fields is up to the compositor. tapwm [does that](../docs/keyboards.md).

## License of the font

`assets/DejaVuSans.ttf` is DejaVu Sans, built into the program for systems without fonts and for
characters that theirs do not have. Its license is in
`assets/DejaVuSans-LICENSE.txt`.
