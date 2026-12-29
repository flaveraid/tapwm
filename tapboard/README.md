# tapboard

An on-screen keyboard for Wayland. It is the default in [tapwm](../README.md) and also works without it.

Requires a compositor with layer-shell and virtual-keyboard:

| Compositor | Status |
|---|---|
| tapwm, Sway | Tested |
| Hyprland, niri, river, labwc | Has the protocols, untested |
| GNOME | Not supported |

## Run

```sh
cargo build --release -p tapboard
./target/release/tapboard
```

tapwm [shows and hides it](../docs/on-screen-keyboard.md) by itself. In other compositors, bind
`tapboard --toggle`. Sway:

```
bindsym $mod+k exec tapboard --toggle
```

## Keys

| Action | Result |
|---|---|
| Tap Shift | One capital |
| Tap Shift twice | Shift lock |
| Tap Ctrl, Alt or Super | Combine with the next key |
| Hold a letter or punctuation mark | Accents and symbols. Slide to one and lift; slide below the key to cancel |
| Slide on Space | Move the cursor. With Shift, select |
| Hold another key | Repeat |
| `{&=` | Letters or symbols |
| Two boxes | Split keyboard |
| Globe | Next [language](#languages) |
| Last key | Close |

## Word suggestions

Up to three words appear above the keys, two per half on the split keyboard. Tap one to use it. Nothing changes by
itself.

- Requires an app that reports its text, and a compositor with input-method, such as tapwm or Sway.
- None for passwords and numbers, if the app marks the field as such.
- What you type is not stored or sent.
- Input methods such as fcitx5 take precedence.
- Turn off: `suggestions = false`.

## Settings

With tapwm, use the [settings app](../docs/settings-app.md), or `~/.config/tapboard/config.toml`. Changes apply
immediately. Print the defaults, with an explanation of every setting:

```sh
mkdir -p ~/.config/tapboard
tapboard --print-config > ~/.config/tapboard/config.toml
```

- **Theme:** `"auto"` follows the desktop through xdg-desktop-portal, and is dark without it.
- **Side margins** ignore touches, so you can hold the tablet there.
- **Split keyboard** covers the window. To make windows shrink instead: `split-over-windows = false`.
- **Colors:** set `key`, `text`, `active` and `active-text`; the others are derived from them.
  They can [follow the wallpaper](../docs/themes.md#colors-from-the-wallpaper).

### Languages

The globe key switches between the languages in `layouts`:

```toml
layouts = ["en", "de"]
```

Czech `cs`, Danish `da`, Dutch `nl`, English `en`, Finnish `fi`, French `fr`, German `de`, Greek `el`, Italian `it`,
Norwegian `nb`, Polish `pl`, Portuguese `pt`, Russian `ru`, Spanish `es`, Swedish `sv`, Ukrainian `uk`.

With Ctrl, Alt or Super, Greek, Russian and Ukrainian use English letters.

For Chinese, Japanese and others, see [Input methods](../docs/input-methods.md).

### Custom layouts

Create a file such as `~/.config/tapboard/layouts/dvorak.toml` and add `"dvorak"` to `layouts`. Restart tapboard.

```toml
name = "Dvorak"
# "gap" is where the keyboard splits.
rows = [
    "' , . p y gap f g c r l",
    "a o e u i gap d h t n s",
    "; q j k x gap b m w v z -",
]
# Word list of this language, or your own dvorak.txt: one word per line, most common first.
words = "en"

[hold]
n = "ñ"
```

A file named like a built-in language replaces it. The keys around the letters are in `[layout]` in `config.toml`.

### Held keys

```toml
[hold]
s = "ß # ś š"
"1" = "! ¡ ¹"
j = ""
```

- The first character is shown on the key and typed without sliding. `""` turns the key off.
- Applies to all languages and replaces their own characters for that key.
- `hold-delay`: hold time in milliseconds.
- `hold-keys = false` and `slide-on-space = false`: keys repeat instead.

Keys with characters type when the finger lifts, and do not repeat except with Ctrl, Alt or Super.

## Known issues

See [Known issues](../docs/known-issues.md#keyboard).

## License

MIT, except:

- `assets/DejaVuSans.ttf`, the fallback font: [license](assets/DejaVuSans-LICENSE.txt)
- `../tap-keyboard/assets/words/`: [CC BY-SA 4.0](../tap-keyboard/assets/words/LICENSE.md). Made by `../tools/word-lists.py`
