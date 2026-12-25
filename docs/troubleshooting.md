# When something goes wrong

## Get a log

If you start tapwm from the login screen, the log is in `~/.local/state/tapwm/tapwm.log`, and
that of the time before in `tapwm.log.old`.

Otherwise, run it like this and look at `tapwm.log`:

```sh
TAPWM_LOG=debug ./target/release/tapwm -e foot 2> tapwm.log
```

## Common questions

- **A program quits by itself.** Look for "Disconnected a program" in the log: that is tapwm
  cutting off a program, with the reason.
- **The screen is empty after you log in.** If there is a mistake in the settings file, a message
  on the screen says what it is. Otherwise a program in `startup` did not start: look in the log
  for its name, and for "Limits:" if you use [limits](limits.md). Super+Return opens a terminal.
- **A setting does nothing.** `tapwm --check-config` explains mistakes in the settings file.
- **A window floats and should not, or the other way around.** See
  [why a window floats](floating-windows.md#see-why-a-window-floats).
- **The colors do not follow the wallpaper.** See
  [if the colors do not appear](colors.md#if-the-colors-do-not-appear).
- **The lock screen does not take your password.** See
  [before you rely on it](lock-screen.md#before-you-rely-on-it).

## Seeing what happens

To see gestures, keyboard changes and other events as they happen, set `event-command`.
With `mako` and `notify-send` installed, this shows them as notifications:

```toml
startup = ["mako"]
event-command = 'notify-send -t 3000 tapwm "$TAPWM_EVENT"'
```
