# Limits for other programs

By default, every program outside a sandbox may do everything in
[this table](app-permissions.md#who-gets-what). You can limit that
to a list of programs, which only the administrator can change. This is new and
experimental. It has been tried briefly on one tablet with Dux, and not with Noctalia.

## Turn it on

From the folder with the tapwm source:

```sh
sudo install -Dm644 assets/programs.toml -t /etc/tapwm
sudoedit /etc/tapwm/programs.toml
tapwm --check-config
```

Then log out and in again. The file explains itself: it says which programs may take
screenshots, read the clipboard and so on. All others get what a sandboxed app gets. To turn
the limits off, remove the file.

## How it works

When a program connects, tapwm asks the kernel which process that is, and which file it runs.
It has to be the file in the list. Also, tapwm itself or another program in the list has to have
started it, so that an app cannot just run `grim`. This needs Linux 6.5 or newer, but not
systemd. On an older kernel, the file has no effect.

## What stops working

Expect at least this:

- `grim`, `wl-paste` and the like do nothing useful in a terminal. They still work from a
  gesture, as tapwm starts those.
- What a shell starts and then lets go of, as it does with apps, is not allowed more, even if
  it is in the list. A shell that was not started by tapwm, but by systemd for example, is not
  either.
- Sharing the screen, if the program that asks which screen to share is not in the list. The
  list has `slurp`, `bemenu` and `wmenu`. See [Sharing the screen](programs.md#sharing-the-screen).
- After an update, a program that is still running may lose its access until you start it again.

## See what was decided

The log says what tapwm decided about each program, and why:

```sh
grep -a "Limits:" ~/.local/state/tapwm/tapwm.log
```

If no program that is installed may lock the screen, it does not lock.

## This is not a wall

The list stops programs that simply help themselves, not one that was
written to get around it. Such a program could still:

- change the settings of tapwm, or those of a shell in the list, which are in your home folder
- ask a program in the list for a favor. For example, Dux has commands for the clipboard
  history, and portals decide for themselves whether to ask you before a screenshot
- take over a running program with a debugger, unless your system prevents that. It does if
  `sysctl kernel.yama.ptrace_scope` says 1 or more.
