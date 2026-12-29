# Packaging

To install the Fedora packages, see [Install](install.md#fedora).

## Build

```sh
sudo dnf install cargo git-core rpm-build zstd 'dnf5-command(builddep)'
packaging/fedora/srpm.sh /tmp/tapwm
sudo dnf builddep /tmp/tapwm/tapwm-*.src.rpm
rpmbuild --rebuild --define "_rpmdir /tmp/tapwm" /tmp/tapwm/tapwm-*.src.rpm
sudo dnf install /tmp/tapwm/*/tapwm-[0-9]*.rpm /tmp/tapwm/*/tapboard-[0-9]*.rpm \
    /tmp/tapwm/*/tap-settings-[0-9]*.rpm /tmp/tapwm/*/tap-shell-[0-9]*.rpm
```

Packs the last commit, without uncommitted changes. The build runs the tests.

## Files

| File | Path |
|---|---|
| Session wrapper | `/usr/bin/tapwm-session` |
| Login screen entry | `/usr/share/wayland-sessions/tapwm.desktop` |
| Settings app launcher | `/usr/share/applications/tap-settings.desktop` |
| Settings app icon | `/usr/share/icons/hicolor/scalable/apps/tap-settings.svg` |
| Portal settings | `/usr/share/xdg-desktop-portal/tapwm-portals.conf` |
| Wallpaper | `/usr/share/tapwm/wallpaper.jpg` |
| matugen templates | `/usr/share/tapwm/matugen/` |
| PAM rules of tap-lock | `/etc/pam.d/tap-lock` |
| Example of [program limits](limits.md), not active | `/usr/share/tapwm/programs.toml` |

## Versions

| Version | Build |
|---|---|
| `0.3.0~20261224120000.g1234567` | Before the release of 0.3.0 |
| `0.3.0` | Release tag `v0.3.0` |
| `0.3.0^20261224193437.gc9c40dc` | After the release, before `Cargo.toml` says 0.4.0 |

## Copr

Source type SCM, build method `make srpm`, with `.copr/Makefile`. Builds `main` or a release tag; `srpm.sh` fetches tags
and vendors crates, then the RPM build runs without network access. The owner starts a build:

```sh
copr-cli build-package tapwm --name tapwm
```

## CI

`.github/workflows/fedora.yml` builds, installs and starts the packages on Fedora 45, for release tags and for pull
requests that change packaging, top-level `assets/` or dependencies. The packages are attached to the run for 90 days.
