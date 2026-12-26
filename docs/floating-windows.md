# Floating windows

A window floats, first in the middle of the screen and at its own size, if its app says one of these
about it:

- It belongs to another window, as most dialogs do, and file pickers that apps open through the
  [portal](programs.md#file-pickers-dark-mode-and-screen-sharing).
- It is a dialog that has to be answered first.
- It cannot be resized, like most password prompts.

All others go on the strip. tapwm does not look at titles, and has no list of apps.

## Moving and closing

A floating window stays with the window that it opened over: it moves along when you swipe,
and is there again when you come back. It keeps clear of the on-screen keyboard, and
shrinks if there is not enough room and its app allows that. Super+Q closes it, or
swipe it up in the [overview](controls.md#the-overview).

Drag the handle above a floating window to move it, with a finger or the mouse. If the window
has a title bar of its own, you can drag that as well. It cannot leave the screen, and the next
window opens in the middle again.

## Change it yourself

Super+F changes a window by hand, and so does a gesture with the action `float`. If an app
says none of the above, you can have all its windows float with its app ID:

You can also choose them in [the settings app](settings-app.md#apps-that-always-float).

```toml
floating-apps = ["org.gnome.Calculator"]
```

## See why a window floats

For each new window, the log has the app ID, what the app said, and why the window floats. After
[starting from the login screen](install.md#starting-from-the-login-screen), this shows it:

```sh
grep -a "New window\|Window changed" ~/.local/state/tapwm/tapwm.log
```
