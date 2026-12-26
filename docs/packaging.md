# Fedora package

There are four packages: `tapwm`, `tapboard`, the on-screen keyboard, `tap-settings`, the
[settings app](settings-app.md), and `tap-shell`. The last one is a [gesture bar](tap-shell.md) and its
[lock screen](lock-screen.md#tap-lock), and is not installed unless you ask for it. tapboard does not
need tapwm. tap-shell is there from version 0.4.0 on, its lock screen and tap-settings from the version
after that.

They are new and come from [Copr](https://copr.fedorainfracloud.org/coprs/flaveraid/tapwm/),
where anyone can offer packages, not from Fedora itself. So far they are only built for Fedora 45
on 64-bit Intel and AMD processors.

## Install

```sh
sudo dnf copr enable flaveraid/tapwm fedora-45-x86_64
sudo dnf install tapwm
```

dnf also installs tapboard, tap-settings and the programs in the default settings, such as `foot`, `fuzzel` and
`swaylock`. Add `--setopt=install_weak_deps=False` if you use others, but keep `swaylock`, see
[Lock screen](lock-screen.md), and add `tapboard` if you want it.

For the gesture bar, run `sudo dnf install tap-shell` and [add it to your settings](tap-shell.md#try-it).

Updates come along with those of the system. Log out and in again after one.

## If you installed tapwm by hand before

[Remove that](install.md#starting-from-the-login-screen) first. Otherwise the old copy in
`/usr/local/bin` is used instead of the package. Your settings stay.

If you use the [limits](limits.md) and `/etc/tapwm/programs.toml` names tapboard, change its path
there to `/usr/bin/tapboard`. With the old path the on-screen keyboard does not come up, not even
on the lock screen. If the list does not name tapboard, there is nothing to change.

## Make the packages yourself

From the folder with the tapwm source:

```sh
sudo dnf install cargo git-core rpm-build zstd 'dnf5-command(builddep)'
packaging/fedora/srpm.sh /tmp/tapwm
sudo dnf builddep /tmp/tapwm/tapwm-*.src.rpm
rpmbuild --rebuild --define "_rpmdir /tmp/tapwm" /tmp/tapwm/tapwm-*.src.rpm
```

This packs the last commit, without changes that you have not committed. It takes longer than
`cargo build --release`, because it also runs the tests. Then:

```sh
sudo dnf install /tmp/tapwm/*/tapwm-[0-9]*.rpm /tmp/tapwm/*/tapboard-[0-9]*.rpm \
    /tmp/tapwm/*/tap-settings-[0-9]*.rpm
```

Add `/tmp/tapwm/*/tap-shell-[0-9]*.rpm` for the gesture bar.

## What goes where

| File | Place |
|---|---|
| Entry for the login screen | `/usr/share/wayland-sessions/tapwm.desktop` |
| Which portal does what | `/usr/share/xdg-desktop-portal/tapwm-portals.conf` |
| Wallpaper | `/usr/share/tapwm/wallpaper.jpg` |
| matugen templates | `/usr/share/tapwm/matugen/` |
| What lets tap-lock check passwords | `/etc/pam.d/tap-lock` |
| Example of the [limits](limits.md), which are off | `/usr/share/tapwm/programs.toml` |

Where the other pages say `assets/`, use `/usr/share/tapwm/`.

## Versions

A commit with a release tag, such as `v0.3.0`, becomes version `0.3.0`. Any other gets the time
and the commit added, so that dnf puts them in the right order:

| Version | What it is |
|---|---|
| `0.3.0~20261224120000.g1234567` | a build before 0.3.0 was released |
| `0.3.0` | the release |
| `0.3.0^20261224193437.gc9c40dc` | a build after that, before `Cargo.toml` says 0.4.0 |

## Copr

The Copr project builds `main` of this repository, or a release tag, with the source type SCM and
`make srpm` as the way to build the source package. `.copr/Makefile` does the rest. The build
itself needs no network. Its owner starts a build with `copr-cli build-package tapwm --name tapwm`.

## Tests

`.github/workflows/fedora.yml` builds the packages on Fedora 45 when a pull request changes
something that matters to them, and for each release. It installs them, and starts tapwm in a
window with a terminal and the on-screen keyboard. The result can be downloaded from the page of
the run for 90 days.
