# Program limits

Optional and experimental. Gives [privileged features](app-permissions.md) only to listed programs; all others get what
a sandboxed app gets. Requires Linux 6.5 or newer; older kernels ignore the list.

## Turn on

From the source folder. With the Fedora package, use `/usr/share/tapwm/programs.toml`.

```sh
sudo install -Dm644 assets/programs.toml -t /etc/tapwm
sudoedit /etc/tapwm/programs.toml
tapwm --check-config
```

Log out and in again. To turn it off, remove the file. The file is ignored if anyone other than root can write it.

`swaylock`, `tap-lock`, `tapboard` and `tap-shell` in `/usr/bin` and `/usr/local/bin` are allowed by default unless
overridden in `/etc/tapwm/programs.toml`. If no lock has succeeded yet and no listed lock program exists (or fails to
start twice), the screen does not lock.

## Rules

A listed program gets access only if tapwm or another listed program started it, unless it has
`started-by-anyone = true` (which cannot be combined with `only-from-tapwm = true`).

This means:

- `tap-shell`, `tapboard` and `tap-lock` default to `only-from-tapwm = true`, so they get access only from a connection
  tapwm makes for them. The setting that starts them must be one program with its options: no shell metacharacters
  (such as `;`, `|`, `&`, `<`, `>`, `(`, `)`, `$`, quotes, wildcards) or `=` in the program name. Starting them any other
  way gives nothing, unless listed with `started-by-anyone = true` instead.
- Other shells, lockers and keyboards can use `only-from-tapwm = true` in `/etc/tapwm/programs.toml` to get the same
  rule.
- The same applies to another listed on-screen keyboard on the lock screen.
- `grim`, `wl-paste` and similar do not work in a terminal. They work when started by tapwm (gestures, keybindings,
  `startup`) or by another listed program.
- Programs that a shell starts and detaches have no access, even if listed.
- A shell started by systemd has no access.
- Screen sharing needs the [program that chooses the screen](programs.md#screen-sharing) in the list.
- After an update, a running program may lose access until it restarts.

## Log

```sh
grep -a "Limits:" ~/.local/state/tapwm/tapwm.log
```

## Not protected

Programs written to get around the limits can still:

- change the settings of tapwm or of a listed shell
- ask a listed program, such as Dux, for the clipboard history, or a portal for a screenshot
- replace themselves with a listed program such as `grim` or `swaylock` and load their own code into it
  (`LD_PRELOAD`), if tapwm started them
- take over a running program with a debugger, unless `sysctl kernel.yama.ptrace_scope` is 1 or more
