# Picture-in-picture

A picture-in-picture video stays in a corner of the screen, on top of your windows, while you
swipe between them. It is not on the strip or in the overview, and it is hidden while the
overview or the lock screen shows.

## Move, resize and close

- **Move:** drag it by the handle above it, with a finger or the mouse, and it goes to the
  nearest corner when you let go. If its app allows it, as Firefox does, you can drag the video
  itself. Super+V sends it to the next corner. You can give a gesture the action
  `picture-in-picture` to do the same.
- **Resize:** pinch it with two fingers, and it stays in its corner. One of them may land a little
  beside it. With a mouse, drag its corners or sides, if its app allows it.
- **Close:** use the button that its app shows on it. After you touch the video, it has the
  keyboard, and Super+Q closes it instead of the window. Touch the window
  to go back.

A second video goes to another corner. If you drag one to a corner that is taken, the two change
places. The video makes room for panels and the on-screen keyboard.

With an [external monitor](monitors.md), a video opens on the screen in use and stays there.
Touch or click it, then swipe left or right with four fingers or press Super+Shift+M to send it to
the next screen. When you unplug the monitor, it goes to the tablet and stays there.

## Which apps it works with

The app has to say that a window is picture-in-picture, with a protocol (`xx-pip-v1`) that is
still experimental. tapwm does not guess from the title of a window.

| App | |
|---|---|
| Firefox | Works with 162, and was tried on a Surface. Older versions may need `widget.wayland.experimental.pip.enabled` in `about:config`. |
| Chromium | Not with 159: the video opens as a normal window. Its source code has support by now, so a later version should work, but that is not tried. |
| Others, such as mpv | Not that we know of. The video is a normal window, which you can let [float](floating-windows.md) with Super+F, but it then stays with the window below it. |
