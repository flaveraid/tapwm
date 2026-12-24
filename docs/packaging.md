# Fedora package

There are two packages, `tapwm` and `tapboard`, the on-screen keyboard. tapboard does not
need tapwm. The packages are new, and are not part of Fedora.

## Make and install them

From the folder with the tapwm source:

```sh
sudo dnf install cargo git-core rpm-build zstd 'dnf5-command(builddep)'
packaging/fedora/srpm.sh /tmp/tapwm
sudo dnf builddep /tmp/tapwm/tapwm-*.src.rpm
rpmbuild --rebuild --define "_rpmdir /tmp/tapwm" /tmp/tapwm/tapwm-*.src.rpm
```

This packs the last commit, without changes that you have not committed. It takes longer than
`cargo build --release`, because it also runs the tests.

If you installed tapwm by hand before, [remove that](install.md#starting-from-the-login-screen)
first. Otherwise the old copy in `/usr/local/bin` is used instead of the package. Your settings
stay.

If you use the [limits](limits.md) and `/etc/tapwm/programs.toml` names tapboard, change its path
there to `/usr/bin/tapboard`. With the old path the on-screen keyboard does not come up, not even
on the lock screen. If the list does not name tapboard, there is nothing to change.

Then:

```sh
sudo dnf install /tmp/tapwm/*/tapwm-[0-9]*.rpm /tmp/tapwm/*/tapboard-[0-9]*.rpm
```

dnf also installs the programs in the default settings, such as `foot`, `fuzzel` and `swaylock`.
Add `--setopt=install_weak_deps=False` if you use others, but keep `swaylock`, see
[Lock screen](lock-screen.md).

## What goes where

| File | Place |
|---|---|
| Entry for the login screen | `/usr/share/wayland-sessions/tapwm.desktop` |
| Which portal does what | `/usr/share/xdg-desktop-portal/tapwm-portals.conf` |
| Wallpaper | `/usr/share/tapwm/wallpaper.jpg` |
| matugen templates | `/usr/share/tapwm/matugen/` |
| Example of the [limits](limits.md), which are off | `/usr/share/tapwm/programs.toml` |

Where the other pages say `assets/`, use `/usr/share/tapwm/`.

## Versions

A commit with a release tag, such as `v0.3.0`, becomes version `0.3.0`. Any other gets the time
and the commit added, such as `0.2.0^20261224143009.gec2c0bf`. dnf sees that as newer than 0.2.0
and older than the next release.

## Copr

[Copr](https://copr.fedorainfracloud.org) can build the packages and offer them to others, with
updates through dnf. In a Copr project, add a package with the source type SCM, this repository
as the clone URL, `main` or a release tag as the committish, and `make srpm` as the way to build
the source package. `.copr/Makefile` does the rest. The build itself needs no network.

## Tests

`.github/workflows/fedora.yml` builds the packages on Fedora 45 when a pull request changes
something that matters to them, and for each release. It installs them, and starts tapwm in a
window with a terminal and the on-screen keyboard. The result can be downloaded from the page of
the run for 90 days.
