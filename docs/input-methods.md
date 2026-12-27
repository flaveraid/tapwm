# Input methods

For Chinese, Japanese and other languages that need more than keys, add `fcitx5` to `startup` in the
[config file](config-files.md).

It works with physical and on-screen keyboards, in apps that support Wayland text fields. Suggestions appear at the
cursor; tap one to use it. It gets no input while the screen is locked, and it replaces the word suggestions of
tapboard.

With [program limits](limits.md), fcitx5 must be in the list, and in `startup` without `-d`.
