# Config files

`tapwm`, `tap-shell`, and `tapboard` each read a TOML config file and reload most changes on save. Print commented defaults with `--print-config` to get started:

```sh
mkdir -p ~/.config/tapwm
tapwm --print-config > ~/.config/tapwm/config.toml
```

The same flag works for `tap-shell` and `tapboard`. Put top-level keys (such as `startup`) above the first `[table]` header.

| Program | Config file |
|---|---|
| `tapwm` | `~/.config/tapwm/config.toml` |
| `tap-shell` | `~/.config/tap-shell/config.toml` |
| `tapboard` | `~/.config/tapboard/config.toml` |
| [Colors](themes.md) | `colors.toml` next to each |

## Applying changes

Changes apply when you save, except for these settings:

- **`tapwm`:** `scale` and `startup` take effect after you log out and back in. `ignore-keyboards` only affects keyboards attached after you save. `x11-command` needs a new login if it was empty at startup or if an X11 app has already connected.
- **`tap-shell`:** `notifications` requires restarting `tap-shell`.

## Errors

Run `tapwm --check-config` to validate `config.toml` and `colors.toml`. Invalid individual entries are skipped without crashing. Errors in `config.toml` and wallpaper commands also show in a banner at the top of the screen, while `colors.toml` errors are only written to the log.

> **Warning:** If a config file cannot be parsed (for example, from a misspelled key), **the entire file is ignored** (including `startup` in `tapwm`). `tap-shell` and `tapboard` print errors to stderr and do not have `--check-config`.

## Animations

Customize timing, easing curves, and styles under `[animations]` in `~/.config/tapwm/config.toml`:

```toml
[animations]
enabled = true
speed = 1.0          # 2.0 is twice as fast

[animations.window-open]
enabled = true
style = "zoom"
duration = 200       # milliseconds
curve = "ease-out"
```

| Table | Animates | `style` supported |
|---|---|---|
| `slide` | Windows on the strip | |
| `split` | Split view | |
| `window-open`, `window-close` | Single windows | Yes |
| `overview` | Overview | |
| `panel-open`, `panel-close` | Launchers, panels, notifications | Yes |
| `on-screen-keyboard` | On-screen keyboard | |
| `rotation` | Screen rotation | |

- **Styles:** `fade`, `zoom`, `slide`, `none`
- **Curves:** `linear`, `ease-out`, `ease-in-out`, `spring`
