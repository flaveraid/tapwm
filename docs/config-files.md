# Config files

| Program | File |
|---|---|
| tapwm | `~/.config/tapwm/config.toml` |
| tap-shell | `~/.config/tap-shell/config.toml` |
| tap-lock | `~/.config/tap-lock/config.toml` |
| tapboard | `~/.config/tapboard/config.toml` |
| [Colors](themes.md) | `colors.toml` next to each |
| [Program limits](limits.md) | `/etc/tapwm/programs.toml` |

Print the defaults, with an explanation of every setting:

```sh
mkdir -p ~/.config/tapwm
tapwm --print-config > ~/.config/tapwm/config.toml
```

The same works for `tap-shell`, `tap-lock` and `tapboard`.

Put settings without a table, such as `startup`, above the first line in square brackets.

## Applying changes

Changes apply when you save, except:

- **tapwm:** `scale` and `startup` require a new login; `ignore-keyboards` applies to keyboards connected afterward,
  and `x11-command` needs a new login if it was empty at start or an X11 app has already connected.
- **tap-shell:** `tray` and `notifications` require a restart of tap-shell.
- **tap-lock:** reads its files when the screen locks (changes apply on the next lock).

## Errors

- `tapwm --check-config` lists mistakes in `config.toml` and `colors.toml`; `config.toml`, wallpaper, and
  `/etc/tapwm/programs.toml` mistakes also appear at the top of the screen (`colors.toml` mistakes are only logged).
- Entries with mistakes are skipped.
- If a config file cannot be read, for example because of a misspelled setting, **all of it is ignored** (`startup`
  included in `tapwm`). `tap-shell`, `tap-lock` and `tapboard` log errors to stderr and have no `--check-config`.

## Animations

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

| Table | Animates | `style` |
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

Noctalia and Dux animate their own panels too. To leave it to them, set `enabled = false` for `panel-open` and
`panel-close`.
