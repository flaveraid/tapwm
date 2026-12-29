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

- **tapwm:** `scale`, `startup`, `ignore-keyboards` and `x11-command` require a new login.
- **tap-shell:** `tray` and `notifications` require a restart of tap-shell.

## Errors

- `tapwm --check-config` lists mistakes. They also appear at the top of the screen.
- Entries with mistakes are skipped.
- If the file cannot be read, for example because of a misspelled setting, **all of it is ignored**, `startup`
  included.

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
