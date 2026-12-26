# Keyboards

When the keyboard is detached or folded back, tapwm starts the on-screen keyboard, and
stops it when the keyboard returns. The default is
[tapboard](../tapboard/README.md), which is built along with tapwm. Set
`on-screen-keyboard` to use another one, or `on-screen-keyboard-auto = false` to show
it only with the gesture. tapboard follows the desktop between dark and light. Its height, side
margins and style are in [the settings app](settings-app.md), too.

## With more than one keyboard

Some tablets report a second keyboard that does not exist. So when one keyboard is
detached, tapwm ignores any others until you type a letter on them. If you use an
external keyboard as well, press a letter on it to close the on-screen one.

## After waking up

After waking up, a keyboard cover often does not say whether it is folded back. So tapwm
waits for what you do first: if you touch the screen, the on-screen keyboard comes up, and
if you type a letter or use the touchpad of the cover, it does not. If it came up although
the cover is open, type a letter to close it.

## Chinese, Japanese and other input methods

`fcitx5` works with apps that support Wayland text fields, and shows its suggestions next
to the text cursor, where you can also tap them. Add it to the startup list. It gets what
you type on a physical keyboard and on the on-screen one, but nothing while the screen is
locked. In apps without such text fields, the keys go straight to the app.

So far this has only been tried with pinyin, on a Surface and in tests with a terminal and
simple GTK text fields. If you [limit what programs may do](limits.md), `fcitx5` has to be in
the list, and the startup list has to say `fcitx5` without `-d`.
