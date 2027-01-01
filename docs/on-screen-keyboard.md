# On-screen keyboard

The default on-screen keyboard is [`tapboard`](../tapboard/README.md), which supports held-key accents, multiple languages, split layout, and themes. Toggle it manually with a two-finger swipe up from the bottom edge, `Super+K`, or the [bar](bar.md) button—opened manually, it stays visible until you close it.

```toml
# ~/.config/tapwm/config.toml
on-screen-keyboard-auto = "tap"
```

To use a different keyboard, set `on-screen-keyboard` in `~/.config/tapwm/config.toml`.

## When it shows

Auto-show only runs while no physical keyboard is attached:

| Value | Behavior |
|---|---|
| `"tap"` | Shows when you tap a text field |
| `"focus"` | Shows whenever a text field is focused |
| `"auto"` | Always shown |
| `"never"` | Manual toggle only |

Apps must report text fields through Wayland `text-input`:

| App | `"tap"` works |
|---|---|
| Firefox 162, Chromium 159 | Yes |
| GTK 3 and 4 | Yes |
| Qt 6 | Recent versions (not 6.4) |
| Qt 5.15 | No |
| `foot` | Yes, on any tap |
| Electron 38, 41, 43, 45 | Yes |
| Electron 36 | Yes, also on non-text taps |
| X11 apps | No |

Except in GTK 4 and Qt 6, tapping elsewhere in a way that moves the cursor into a text field also opens the keyboard.

## Detachable keyboards

- **Caps Lock:** Turns off automatically when the keyboard detaches or folds back.
- **Ghost keyboards:** After detaching, `tapwm` ignores other keyboards until you type a letter on one. To ignore a fake keyboard permanently, list it in `ignore-keyboards`.
- **After waking:** The first touch counts as cover folded back; the first key or touchpad event counts as cover open. Type a letter if the keyboard appears while the cover is open.
- **Hooks:** `keyboard-attached` and `keyboard-detached` run commands on attach/detach.

## Input methods

For Chinese, Japanese, and other input methods, add `fcitx5` to `startup` in `~/.config/tapwm/config.toml`:

```toml
startup = ["fcitx5"]
```

It works with physical and on-screen keyboards in apps that support Wayland text fields. Suggestions appear at the cursor (tap one to accept) and input is blocked on the lock screen.
