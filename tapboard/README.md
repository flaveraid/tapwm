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
| Tap `Shift` | One capital letter |
| Double-tap `Shift` | Shift lock |
| Tap `Ctrl`, `Alt`, or `Super` | Combine with next key |
| Hold a letter or punctuation key | Accents/symbols; slide to pick, or slide below the key to cancel |
| Slide on `Space` | Move cursor (combine with `Shift` to select) |
| Hold other keys | Repeat |
| `{&=` | Switch between letters and symbols |
| Two boxes | Split keyboard |
| Globe | Next [language](#languages) |
| Last key | Close |

Character keys fire on release and only repeat when combined with `Ctrl`, `Alt`, or `Super`.

## Settings

Edit `~/.config/tapboard/config.toml`; changes apply immediately. Print all defaults and comments with:

```sh
mkdir -p ~/.config/tapboard
tapboard --print-config > ~/.config/tapboard/config.toml
```

- **Theme:** `"auto"` follows `xdg-desktop-portal` and falls back to dark without it.
- **Side margins:** Ignore touches along screen edges so you can grip the tablet.
- **Split mode:** Covers windows by default; set `split-over-windows = false` to shrink them instead.
- **Colors:** Set `key`, `text`, `active`, and `active-text` (the rest are derived). Colors can also [follow the wallpaper](../docs/themes.md#colors-from-the-wallpaper).

### Languages

The globe key cycles through `layouts`:

```toml
layouts = ["en", "de"]
```

Supported codes: `cs` (Czech), `da` (Danish), `de` (German), `el` (Greek), `en` (English), `es` (Spanish), `fi` (Finnish), `fr` (French), `it` (Italian), `nb` (Norwegian), `nl` (Dutch), `pl` (Polish), `pt` (Portuguese), `ru` (Russian), `sv` (Swedish), `uk` (Ukrainian).

With `Ctrl`, `Alt`, or `Super`, Greek, Russian, and Ukrainian switch to English letters. For Chinese, Japanese, and similar languages, see [Input methods](../docs/on-screen-keyboard.md#input-methods).

### Custom layouts

Save a file like `~/.config/tapboard/layouts/dvorak.toml`, add `"dvorak"` to `layouts`, and restart `tapboard`. Naming a file after a built-in language overrides it; surrounding keys live under `[layout]` in `config.toml`.

```toml
name = "Dvorak"
# "gap" marks where the keyboard splits.
rows = [
    "' , . p y gap f g c r l",
    "a o e u i gap d h t n s",
    "; q j k x gap b m w v z -",
]

[hold]
n = "ñ"
```

### Held keys

Override held-key popups across all languages (replaces built-in accents for that key):

```toml
[hold]
s = "ß # ś š"
"1" = "! ¡ ¹"
j = ""
```

- **First character:** Shown on the key and sent if you release without sliding (`""` disables the key).
- **Timing & repeat:** `hold-delay` sets hold time in milliseconds. Setting `hold-keys = false` and `slide-on-space = false` makes keys repeat instead.

## Known issues

See [Known issues](../docs/known-issues.md#keyboard).

## License

[MIT](../LICENSE), except `assets/DejaVuSans.ttf` (fallback font): [license](assets/DejaVuSans-LICENSE.txt).
