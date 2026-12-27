# Settings

The easiest way is [the settings app](settings-app.md). This page is about the files that it changes, which
have some settings more.

Those of tapwm are in `~/.config/tapwm/config.toml`:

- gestures, and regions of the screen with gestures of their own
- [shortcuts](tap-shell.md#shortcuts) for the bar and gestures, and their keys in terminals and single apps
- whether the screen turns along with the tablet
- what [external monitors](monitors.md) show, and where they are
- what the [power button](controls.md#the-power-button) does
- when to lock, turn off the screen and sleep [while you do not use it](controls.md#while-you-do-not-use-it)
- touchpad options, such as natural scrolling, tapping and speeds
- whether a portrait screen is [split vertically](controls.md#two-windows-on-the-screen)
- the width of the line between two windows, and of the one that marks the active window
- apps whose windows always [float](floating-windows.md)
- a dot below every finger, [to show touches](controls.md#show-touches) in a recording
- the icons, names and buttons below windows in [the overview](controls.md#the-overview), and its blur
- [animations](animations.md)
- the [colors](colors.md) of the line between windows and the like
- the [wallpaper](settings-app.md#wallpaper)
- the terminal, launcher, lock screen and on-screen keyboard, and programs to start along with tapwm
- commands to run when the keyboard is attached or detached

## Make your own

From the folder with the tapwm source, start from the defaults, which explain every setting:

```sh
mkdir -p ~/.config/tapwm
./target/release/tapwm --print-config > ~/.config/tapwm/config.toml
```

## Changes and mistakes

tapwm picks up changes when you save the file, except for `scale`, `startup`,
`ignore-keyboards` and `x11-command`, which need a restart. It skips entries with mistakes, and
`tapwm --check-config` explains what is wrong with them.

If the file cannot be read at all, for example because a setting is in it twice or its name is
misspelled, tapwm ignores the whole file. Then nothing in `startup` starts, there is no wallpaper, and the screen stays
empty. tapwm shows a message about any mistake at the top of the screen, until you fix or tap it.
