# Lock screen

Super+L or a four-finger swipe down from the top edge locks the screen. A separate
program draws the lock screen and checks your password. The default is `swaylock`; set
`lock-command` to use another one that supports the ext-session-lock protocol. tapwm
never sees whether a password was right, only that the program unlocked.

## While it is locked

While the screen is locked, tapwm shows nothing but the lock screen and the on-screen
keyboard that it started itself. That one works as usual: it is there when the keyboard
is detached, and a two-finger swipe up from the bottom edge shows or hides it. Other
gestures and shortcuts are off, except for switching to another virtual terminal.

## Before you rely on it

Install `swaylock` from your distribution, because it needs permission to check
passwords. Try it once before you rely on it. If it does not accept your password, press
Ctrl+Alt+F4, log in there and run `pkill -n -x tapwm`, which closes your apps.

## Sleep and closing the cover

The screen also locks before the tablet sleeps. tapwm hides everything itself, before the
lock program has even started, and holds up sleep until that is done. So the windows should
not show on waking, whatever the lock program or shell does. This needs systemd-logind or
elogind, which tell tapwm that the tablet is about to sleep.

Closing the cover locks the screen and turns it off at once, also with only seatd.
Opening it, or waking the tablet, turns the screen on again. Putting the tablet to sleep
is up to the system. systemd-logind ignores the cover for the first 30 seconds after
starting or waking up (`HoldoffTimeoutSec` in `logind.conf`), so it can take a while.
With only seatd, also run the lock program from whatever puts the tablet to sleep in
other ways, such as the power button.

Set `lock-on-sleep = false` to not lock in either case.

## Lock after a while

To also lock after five minutes without use, install `swayidle` and add it to the startup
list. Videos that are on screen prevent it, if their player asks for that.

```toml
startup = ["swayidle -w timeout 300 'swaylock -f -c 1e1e1e'"]
```

## If something crashes

If something crashes while the screen is locked:

- The lock program: the screen stays locked and empty, and tapwm starts it again. It stops
  one that hangs, and takes turns between `lock-command` and `swaylock` until one works.
  Only if neither is installed does the screen unlock, because nothing else could do it.
- tapwm: your login on that console ends, so whoever holds the tablet gets a login prompt
  and not your shell. For this, `tapwm` runs as two processes, and the first one watches
  the second. If it cannot tell whether the screen was locked, it ends the login too. It
  does not apply when tapwm runs in a window.
