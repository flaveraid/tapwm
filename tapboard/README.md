# tapboard

A Wayland on-screen keyboard that ships as the default in [`tapwm`](../README.md) and also runs standalone on other compositors with `layer-shell` and `virtual-keyboard`.

```sh
cargo build --release -p tapboard
./target/release/tapboard
```

| Compositor | Status |
|---|---|
| `tapwm`, Sway | Tested |
| Hyprland, niri, river, labwc | Has required protocols, untested |
| GNOME | Not supported |

`tapwm` [shows and hides it automatically](../docs/on-screen-keyboard.md). In other compositors, bind `tapboard --toggle` (for example in Sway: `bindsym $mod+k exec tapboard --toggle`).

## Keys

| Action | Result |
|---|---|
| Tap `Shift` | Type one capital letter |
| Double-tap `Shift` | Turn Shift lock on or off |
| Tap `Ctrl`, `Alt`, or `Super` | Apply that modifier to the next key you tap |
| Hold a letter or punctuation key | Show accents or symbols. Slide to one to type it, or slide below the key to cancel |
| Slide on `Space` | Move the text cursor (combine with `Shift` to select text) |
| Hold other keys | Repeat the key |
| `{&=` | Switch between letters and symbols |
| Two boxes | Split the keyboard into left and right halves, or join it back |
| Globe | Switch to the next [language](#languages) |
| Last key | Close the keyboard |

Character keys type when you lift your finger, and they only repeat when combined with `Ctrl`, `Alt`, or `Super`.

## Settings

Edit `~/.config/tapboard/config.toml`; changes apply immediately. To print all default settings with comments:

```sh
mkdir -p ~/.config/tapboard
tapboard --print-config > ~/.config/tapboard/config.toml
```

- **Theme:** `"auto"` follows the system light or dark preference reported by `xdg-desktop-portal`, and falls back to dark if no portal is running.
- **Width:** `width` sets the centered keyboard area width in logical pixels (`0` or anything wider than the screen fills it). Touches beside the keys do nothing so you can hold the tablet without typing. `split-width` sets each half's width when split.
- **Split mode:** When split into two halves, the keyboard floats over windows by default. Set `split-over-windows = false` to resize windows so they sit above it instead.
- **Colors:** Set `key`, `text`, `active`, and `active-text`. The remaining colors are calculated from those four automatically. Colors can also [follow the wallpaper](../docs/themes.md#colors-from-the-wallpaper).

### Languages

The globe key cycles through the languages listed in `layouts`:

```toml
layouts = ["en", "de"]
```

Supported codes: `cs` (Czech), `da` (Danish), `de` (German), `el` (Greek), `en` (English), `es` (Spanish), `fi` (Finnish), `fr` (French), `it` (Italian), `nb` (Norwegian), `nl` (Dutch), `pl` (Polish), `pt` (Portuguese), `ru` (Russian), `sv` (Swedish), `uk` (Ukrainian).

While `Ctrl`, `Alt`, or `Super` is active, Greek, Russian, and Ukrainian layouts temporarily show English letters so standard keyboard shortcuts work. For Chinese, Japanese, and similar languages, see [Input methods](../docs/on-screen-keyboard.md#input-methods).

### Custom layouts

Create a file such as `~/.config/tapboard/layouts/dvorak.toml`, add `"dvorak"` to `layouts` in `config.toml`, and restart `tapboard`. To override a built-in language, name the file after its code (for example `de.toml`). Non-letter keys around the edges of the keyboard (such as `Shift`, `Enter`, and `Backspace`) are configured under `[layout]` in `config.toml`.

```toml
name = "Dvorak"
# "gap" marks where the keyboard splits into two halves.
rows = [
    "' , . p y gap f g c r l",
    "a o e u i gap d h t n s",
    "; q j k x gap b m w v z -",
]

[hold]
n = "ñ"
```

### Held keys

You can override the accents and symbols shown when holding a key across all languages. This replaces the built-in choices for that key:

```toml
[hold]
s = "ß # ś š"
"1" = "! ¡ ¹"
j = ""
```

- **First character:** The first character is shown on the key and typed if you release without sliding. An empty string (`""`) disables the key.
- **Timing and repeat:** `hold-delay` sets how long to hold a key in milliseconds. Setting both `hold-keys = false` and `slide-on-space = false` makes holding a key repeat it instead of opening a popup or moving the cursor.

## Known issues

See [Known issues](../docs/known-issues.md#keyboard).

## License

[MIT](../LICENSE), except for `assets/DejaVuSans.ttf` (the fallback font), which has its own [license](assets/DejaVuSans-LICENSE.txt).
