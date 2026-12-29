# On-screen keyboard

Show or hide it with a two-finger swipe up from the bottom edge, Super+K, or the button on the [bar](bar.md) (tapwm, with
`on-screen-keyboard` set). Opened this way, it stays until you close it.

The default is [tapboard](../tapboard/README.md): keys, held keys, word suggestions, languages, split keyboard and
themes. To use another one, set `on-screen-keyboard`.

## When it shows

While no physical keyboard is attached. Change it in [Settings](settings-app.md) > **Typing**, or:

```toml
on-screen-keyboard-auto = "tap"
```

| Value | Shows |
|---|---|
| `"tap"` | When you tap a text field |
| `"focus"` | When a text field is active |
| `"auto"` | Always |
| `"never"` | Only by hand |

The app has to report its text fields:

| App | `"tap"` works |
|---|---|
| Firefox 162, Chromium 159 | Yes |
| GTK 3 and 4 | Yes |
| Qt 6 | Yes, with recent versions; not with 6.4 |
| Qt 5.15 | No |
| foot | Yes, on any tap |
| Electron 38, 41, 43, 45 | Yes |
| Electron 36 | Yes, but also on other taps |
| X11 apps | No |

Except in GTK 4 and Qt 6 apps, it also appears when a tap elsewhere puts the cursor in a text field.

## Detachable keyboards

- **Caps Lock** turns off when the keyboard is detached or folded back.
- **Second keyboard:** after detaching, tapwm ignores other keyboards until you type a letter on one. Some tablets
  report keyboards that do not exist. To always ignore one, use `ignore-keyboards`.
- **After waking:** the first touch counts as cover folded back, the first key or touchpad use as cover open. If the
  on-screen keyboard appears with the cover open, type a letter.
- **Commands:** `keyboard-attached` and `keyboard-detached` run a command.
