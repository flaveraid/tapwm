# Lock screen

Super+L or a four-finger swipe down from the top edge locks the screen. A separate
program draws the lock screen and checks your password. The default is `swaylock`. There is
also [tap-lock](#tap-lock), made for touch, and you can set `lock-command` to any other that
supports the ext-session-lock protocol. tapwm never sees whether a password was right, only
that the program unlocked.

## tap-lock

This is the lock screen of [tap-shell](tap-shell.md), and has its look. It shows the time, the
date and the battery over your wallpaper.

- Swipe up, tap or press a key to get the field for the password. Without a keyboard, the
  on-screen keyboard comes along.
- Hold the eye to see what you typed.
- Swipe down, or press Escape twice, to put the field away. After 30 seconds without use it goes by
  itself, and what you typed is forgotten.

It is new. It has been tested with simulated fingers and in a window on another desktop, with real
passwords, but not on a tablet yet.

It comes with the package of tap-shell. If you build tapwm yourself, it needs a file that allows it to
check passwords. From the folder with the tapwm source:

```sh
sudo install -Dm755 target/release/tap-lock -t /usr/local/bin
sudo install -Dm644 tap-lock/assets/pam.conf /etc/pam.d/tap-lock
```

That file is for systems where `/etc/pam.d/login` exists, as on Fedora, Debian and most others.
Without it, tap-lock does not lock, and tapwm starts `swaylock` instead. So keep that installed.

Then set it in the [settings of tapwm](settings.md), which works from the next time you lock:

```toml
lock-command = "tap-lock"
```

If you lock [after a while](#lock-after-a-while) with `swayidle`, change the command there too.

The colors and the way to write the time are those in the settings of tap-shell, which does not have to
run for this. In another compositor with ext-session-lock it should work too, but there is no
wallpaper then, and it does not bring an on-screen keyboard.

What it does not do:

- It only knows passwords: no PIN, fingerprint or face. If your system asks for something else as
  well, such as a code, it cannot unlock.
- Keys that combine, such as an accent and then a letter, do not work in the password.
- It does not show notifications or what is playing.

The password goes to PAM, the part of the system that decides about logins, in a process of its own.
tap-lock keeps other programs of yours from reading its memory, and overwrites the password after
use. That lowers the risk, but copies can remain, for example of single keys.

## While it is locked

While the screen is locked, tapwm shows nothing but the lock screen and the on-screen
keyboard that it started itself. That one works as usual: it is there when the keyboard
is detached, and a two-finger swipe up from the bottom edge shows or hides it. Other
gestures and shortcuts are off, except for switching to another virtual terminal.

A lock screen that is see-through, as tap-lock is, has the wallpaper behind it. That is the lowest thing
in the background, and only if it fills the screen, so files on a desktop or widgets should not
show. `swaylock` with its default settings in tapwm is not see-through.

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
other ways, such as acpid when you press the power button.

Set `lock-on-sleep = false` to not lock in either case.

## Lock after a while

To also lock after five minutes without use, install `swayidle` and add it to the startup
list. Videos that are on screen prevent it, if their player asks for that.

```toml
startup = ["swayidle -w timeout 300 'swaylock -f -c 1e1e1e'"]
```

With tap-lock, that is `'tap-lock &'` in place of the `swaylock` command.

## If something crashes

If something crashes while the screen is locked:

- The lock program: the screen stays locked and empty, and tapwm starts it again. It stops
  one that hangs, and takes turns between `lock-command` and `swaylock` until one works.
  Only if neither is installed does the screen unlock, because nothing else could do it.
- tapwm: your login on that console ends, so whoever holds the tablet gets a login prompt
  and not your shell. For this, `tapwm` runs as two processes, and the first one watches
  the second. If it cannot tell whether the screen was locked, it ends the login too. It
  does not apply when tapwm runs in a window.
