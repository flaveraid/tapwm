# Desktop shells

tapwm handles the screen, input, gestures and window placement. Everything else is up
to other programs: the launcher, panel, wallpaper, notifications, lock screen and so on.
A desktop shell has all of these. You can also [pick a program for each](programs.md).

[Noctalia](https://noctalia.dev) 5.8 and [Dux](https://duxlabs.dev) 2.2 (formerly Dank
Material Shell) have been tried with tapwm in a virtual machine, and Dux on a Surface.

tapwm is getting [a shell of its own](tap-shell.md), with a gesture bar and a control panel. It is
meant to run along with one of these as well, but that has not been tried on a tablet yet.

## Noctalia

Put this in the [settings file](settings.md):

```toml
startup = ["noctalia"]
launcher = "noctalia msg panel-toggle launcher"
lock-command = "noctalia msg session lock || swaylock --indicator-idle-visible -c 1e1e1e"
```

## Dux

Put this in the [settings file](settings.md):

```toml
startup = ["dms run"]
launcher = "dms ipc call launcher toggle"
lock-command = "dms ipc call lock lock || swaylock --indicator-idle-visible -c 1e1e1e"
```

## Keep swaylock

Keep `swaylock` installed. If the shell crashes, or does not lock the screen within a few
seconds, `swaylock` takes over, so that you can still unlock it.

## What is different

The shells do not know tapwm by name, so they leave out what they only offer for
compositors that they do know.

What they call workspaces are the screenfuls on the strip here: one mark for each, and a tap on
it goes there. The empty screen after the last window has one while it shows.

Dux can blur what is behind its panels if the compositor offers `ext-background-effect-v1`, which
tapwm does. This has not been tried with Dux yet, only with tap-shell.

## Dux as a systemd service

`dms systemd enable` only knows a few compositors, and you do not need it with the
`startup` line above. If you would rather have systemd run Dux, leave it out of `startup`
and run this instead:

```sh
systemctl --user add-wants tapwm-session.service dms.service
```
