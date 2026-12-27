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
- Hold a letter or punctuation mark for accents and symbols. They show above the key: slide to one and
  let go. Without sliding you get the one in the corner of the key. Slide down below the key to
  type nothing.
- Slide sideways on Space to move the text cursor. With Shift on, this selects text.
- Hold any other key, such as Backspace, to repeat it.
- `{&=` switches between letters and symbols.
- The key with two boxes splits the keyboard into two halves at the edges, for typing with your thumbs,
  and brings the whole one back. It is remembered in the settings file.
- The key with a globe goes to the next language, whose name is on Space. It is only there if you have
  [more than one](#languages).
- The last key, which points down, closes the keyboard.

The keys use the sans-serif font of your system.

## Word suggestions

Above the keys are up to three words that go with what you type, or two on each half of the split
keyboard. Tap one to have it instead of what you typed, with a space after it. That space goes away again
if a comma or a period comes next. A word is also found with one mistake in it, or without its accents.
Nothing changes unless you tap it.

- They need an app that tells keyboards what is in its text field, and a compositor with the
  input-method protocol, such as tapwm or Sway. This was tried with GTK 3 and 4 and Chromium 159, with
  simulated fingers. Terminals and X11 apps get none, and there is no empty space for them there.
- There are none for passwords, PINs, numbers and the like, if the app says that this is what the field is
  for.
- What you type is not stored and goes nowhere. So it does not learn your words, either.
- An input method such as fcitx5 goes first, as it has suggestions of its own. On compositors other than
  tapwm, it is whichever starts first.
- The words are the 20,000 most common ones of each language, from collections of texts. Some are missing,
  some are odd, and some names have no capital letter.

They take about 6 MB of memory while they show. `suggestions = false` turns them off.

## Settings

The height, side margins, split keyboard, held keys, languages, suggestions, theme, colors and layouts are set in `~/.config/tapboard/config.toml`. Start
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

Changes in this file apply at once. With tapwm, the [settings app](../docs/settings-app.md) can change
everything but the places of the keys, the characters of held keys and the single colors.

The side margins are empty space at the left and at the right of the keys. Touches there do nothing,
so you can hold the tablet by its sides.

The split keyboard lies over the window, which shows between the halves. That can hide the text you
write if it is at the bottom of the window. Set `split-over-windows = false` to have windows make room
instead. `split-width` is how wide the keys of each half are. If you have layouts of your own from
before, add the `split` key to them, or use the settings app.

### Languages

`layouts` lists the languages that you type in, and the globe key goes from one to the next:

```toml
layouts = ["en", "de"]
```

There are Czech (`cs`), Danish (`da`), Dutch (`nl`), English (`en`), Finnish (`fi`), French (`fr`), German
(`de`), Greek (`el`), Italian (`it`), Norwegian (`nb`), Polish (`pl`), Portuguese (`pt`), Russian (`ru`),
Spanish (`es`), Swedish (`sv`) and Ukrainian (`uk`). Each has its own letters, accents on held keys and
words. The letters are where they are on usual keyboards, but some accents are only on held keys. If you use
one of these every day and something is in the wrong place, please say so.

With Ctrl, Alt or Super on, Greek, Russian and Ukrainian show English letters, so that shortcuts such as
Ctrl+C work.

For another language or layout, make a file such as `~/.config/tapboard/layouts/dvorak.toml` and add
`"dvorak"` to `layouts`:

```toml
name = "Dvorak"
# The gap is where the keyboard splits.
rows = [
    "' , . p y gap f g c r l",
    "a o e u i gap d h t n s",
    "; q j k x gap b m w v z -",
]
# Take the words of this one. Or put your own in dvorak.txt, one on each line, the most common first.
words = "en"

[hold]
n = "ñ"
```

A file with the name of a language that is built in goes before that. tapboard reads these files when it
starts.

The table `[layout]` in the settings has the keys around the letters. In it, `row1`, `row2` and `row3` stand
for the rows of the language. If you have letters of your own there from before, they are used for English only.

### Held keys

The table `[hold]` says what each key offers. Any character will do, also from other alphabets:

```toml
[hold]
s = "ß # ś š"
"1" = "! ¡ ¹"
j = ""
```

The first one goes in the corner of the key. A key with `""` offers nothing. This is for all languages, and
takes the place of what they have for the key.

Keys that offer something type when the finger lifts, or as soon as another one lands. So they no
longer repeat while they are held, except together with Ctrl, Alt or Super. To have them type at
once and repeat, as in version 0.5.0 and older, set `hold-keys = false`. For Space, that is
`slide-on-space = false`. `hold-delay` is for how long to hold a key, in milliseconds.

Characters that are not on a US keyboard are typed with AltGr or keys such as F13, on a keyboard
that apps think you have. This was tried in a terminal, in the search of tap-shell and in an X11
terminal.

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

- Suggesting the next word, autocorrect and swipe typing
- Languages that need more than letters on keys. For Chinese, Japanese and others, see
  [input methods](../docs/keyboards.md#chinese-japanese-and-other-input-methods)
- Languages that are written from right to left

Showing up by itself for text fields is up to the compositor. tapwm [does that](../docs/keyboards.md).

## Licenses of the font and the words

`assets/DejaVuSans.ttf` is DejaVu Sans, built into the program for systems without fonts and for
characters that theirs do not have. Its license is in
`assets/DejaVuSans-LICENSE.txt`.

The word lists in `assets/words/` are under the Creative Commons Attribution-ShareAlike 4.0 license. [Their
page](assets/words/LICENSE.md) says where they come from. `tools/word-lists.py` makes them.
