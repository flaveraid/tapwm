# Lock screen

Super+L, or a four-finger swipe down from the top edge.

A separate program shows the lock screen and checks the password. The default is `swaylock`. Any program that
supports `ext-session-lock` works; set `lock-command`.

## Before you rely on it

1. Install `swaylock` from your distribution. Keep it installed: it takes over if another lock program fails.
2. Lock once and unlock.
3. If your password is not accepted, press Ctrl+Alt+F4, log in and run `pkill -n -x tapwm`. **This closes your apps.**

## tap-lock

A lock screen for touch, with the look of [tap-shell](bar.md). tap-shell does not have to run, and `tap-lock` reads its
own settings from `~/.config/tap-lock/config.toml` (or `-c` / `--config <FILE>`), with `colors.toml` next to it (only
`piece`, `text`, `active` and `active-text`; no matugen template). Run `tap-lock --print-config` for the defaults.

- Swipe up, tap or press a key for the password field.
- Hold the eye to show the password.
- Swipe down, or press Escape (once when empty; twice to clear text and close), to close the field. It also closes after
  30 seconds without input.

**Fedora:** part of the `tap-shell` package.

**From source:**

```sh
sudo install -Dm755 target/release/tap-lock -t /usr/local/bin
sudo install -Dm644 tap-lock/assets/pam.conf /etc/pam.d/tap-lock
```

The second file requires `/etc/pam.d/login`. Without it, `swaylock` starts instead.

**Enable** in [Settings](settings-app.md) > **Locking**, or:

```toml
lock-command = "tap-lock"
```

Security: passwords only, no PIN or fingerprint, and no second factor. A separate process checks the password through
PAM. Other programs of the same user cannot read the memory of tap-lock, and it overwrites the password after use, but
copies of single keys can remain.

## While locked

- Only the lock screen, the on-screen keyboard and, behind see-through lock screens, the wallpaper are visible.
- Gestures and shortcuts are off, except for the on-screen keyboard, switching virtual terminals, sleep, power menu
  (sleeps while locked), screen off, power off, and `[[key]]` bindings with `when-locked = true` (including the default
  volume keys).

## Sleep and cover

- **Sleep:** the screen locks first. Requires logind or elogind. With seatd only, also run the lock program from
  whatever puts the tablet to sleep.
- **Closing the cover:** locks and turns off the screen. logind decides about sleep, and ignores the cover for 30
  seconds after starting or waking (`HoldoffTimeoutSec`).
- **Turn off:** `lock-on-sleep = false`.

To lock when idle, see [Power](power.md#idle).

## Crashes while locked

- **Lock program:** the screen stays locked. tapwm restarts it, alternating with `swaylock`. The screen unlocks only
  if neither is installed.
- **tapwm:** the login session ends, so nobody gets to your apps or a shell. Outside a window, `tapwm` starts the
  compositor in a second process and watches it, which is why two `tapwm` processes appear in `ps`.
