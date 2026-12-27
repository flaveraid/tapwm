# Keyboards

When the keyboard is detached or folded back, tapwm shows the on-screen keyboard once you tap a text
field, and hides it when you leave that. Swiping up from the bottom edge with two fingers shows
or hides it at any time, and so does the [button on the
bar](tap-shell.md#the-keyboard-button). If you open it that way, it stays until you close it.

`on-screen-keyboard-auto` sets when it shows by itself:

| Value | While the keyboard is detached |
|---|---|
| `"tap"` | When you tap a text field, until you leave that. This is the default |
| `"focus"` | Whenever there is a text field to type in, also if the app chose it by itself |
| `"auto"` | All the time |
| `"never"` | Never, only with the gesture or the button |

Files from older versions keep working: `true` is `"auto"`, `false` is `"never"` and `"text-fields"` is
`"tap"`.

The default is [tapboard](../tapboard/README.md), which is built along with tapwm. Set
`on-screen-keyboard` to use another one. tapboard follows the desktop between dark and light. Its
height, side margins and style are in [the settings app](settings-app.md), too, and so is when it shows.
Hold a letter for accents and symbols, and slide on Space to move the text cursor. [Its own
page](../tapboard/README.md#keys) has more on that, and on how to choose the characters.
The key with two boxes [splits it](../tapboard/README.md#keys) into two halves for your thumbs.

It has letters for [16 languages](../tapboard/README.md#languages), which you choose in the settings app. In
apps that tell keyboards what is in their text fields, it
[suggests words](../tapboard/README.md#word-suggestions) above the keys. Only the on-screen keyboard uses these
languages, not the physical one.

### Which apps report their text fields

The keyboard can only come for text fields that the app tells tapwm about. This was tried with simulated
fingers, not on a tablet yet:

| App | Does it come up with `"tap"`? |
|---|---|
| Firefox 162, Chromium 159 | Yes |
| GTK 3 and 4 apps, such as GNOME Text Editor | Yes |
| Qt 6 apps, tried with a recent Kate | Yes. Not with Qt 5.15 and 6.4 |
| The foot terminal | Yes, wherever you tap |
| Electron 38, 41, 43 and 45 | Yes |
| Electron 36 | Yes, but also when you tap something else |
| X11 apps | No |

Use the gesture where it does not come up.

Only GTK 4 and Qt 6 apps say that the text field itself was tapped, tried with GTK 4.24 and Qt 6.12. Of
other apps, such as Firefox, Chromium and those made with Electron, tapwm only knows that there is a text
field. There, `"tap"` means that you tapped something in the window and there is a text field right
afterwards. So the keyboard also comes up when a button moves the cursor into a text field, or leaves it
in one.

## Caps Lock

Caps Lock turns off when the keyboard is detached or folded back. It is not for the on-screen keyboard,
which has a Shift key of its own to lock.

## With more than one keyboard

Some tablets report a second keyboard that does not exist. So when one keyboard is
detached, tapwm ignores any others until you type a letter on them. If you use an
external keyboard as well, press a letter on it to close the on-screen one.

## After waking up

After waking up, a keyboard cover often does not say whether it is folded back. So tapwm
waits for what you do first: if you touch the screen, it takes the cover as folded back, and
if you type a letter or use the touchpad of the cover, it does not. If the on-screen keyboard
comes up although the cover is open, type a letter to close it.

## Chinese, Japanese and other input methods

`fcitx5` works with apps that support Wayland text fields, and shows its suggestions next
to the text cursor, where you can also tap them. Add it to the startup list. It gets what
you type on a physical keyboard and on the on-screen one, but nothing while the screen is
locked. In apps without such text fields, the keys go straight to the app. While it runs, tapboard does
not suggest words of its own.

So far this has only been tried with pinyin, on a Surface and in tests with a terminal and
simple GTK text fields. If you [limit what programs may do](limits.md), `fcitx5` has to be in
the list, and the startup list has to say `fcitx5` without `-d`.
