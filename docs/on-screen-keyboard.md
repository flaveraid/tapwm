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
| `foot` | Yes, tapping anywhere in the window opens it |
| Electron 38, 41, 43, 45 | Yes |
| Electron 36 | Yes, though tapping outside a text field may also open it |
| X11 apps | No |

Except in GTK 4 and Qt 6, tapping elsewhere in a window also opens the keyboard if that tap moves the cursor into a text field.

## Detachable keyboards

- **Caps Lock:** Turns off automatically when the keyboard detaches or folds back.
- **Extra or fake keyboards:** After a keyboard detaches, `tapwm` ignores any other keyboard devices until you actually type a letter on one. Some tablets report keyboard devices that do not physically exist; to ignore one permanently, list its name in `ignore-keyboards`.
- **After waking from sleep:** `tapwm` cannot always tell whether a keyboard cover is open or folded back. The first touch makes it treat the cover as folded back (showing the on-screen keyboard), while the first key press or touchpad event makes it treat the cover as open. If the on-screen keyboard appears while your cover is open, type any letter key to dismiss it.
- **Hooks:** `keyboard-attached` and `keyboard-detached` run shell commands when a keyboard attaches or detaches.

## Input methods

For Chinese, Japanese, and other input methods, add `fcitx5` to `startup` in `~/.config/tapwm/config.toml`:

```toml
startup = ["fcitx5"]
```

It works with physical and on-screen keyboards in apps that support Wayland text fields. Suggestions appear at the cursor (tap one to accept) and input is blocked on the lock screen.
