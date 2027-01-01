# Packaging

Build Fedora RPMs from the latest commit using `packaging/fedora/srpm.sh` and `rpmbuild`. For end-user installation from Copr, see [Install](install.md#fedora).

```sh
sudo dnf install cargo git-core rpm-build zstd 'dnf5-command(builddep)'
packaging/fedora/srpm.sh /tmp/tapwm
sudo dnf builddep /tmp/tapwm/tapwm-*.src.rpm
rpmbuild --rebuild --define "_rpmdir /tmp/tapwm" /tmp/tapwm/tapwm-*.src.rpm
sudo dnf install /tmp/tapwm/*/tapwm-[0-9]*.rpm /tmp/tapwm/*/tapboard-[0-9]*.rpm \
    /tmp/tapwm/*/tap-shell-[0-9]*.rpm
```

> **Warning:** `srpm.sh` packs the latest commit and ignores uncommitted changes. The RPM build runs the full test suite.

## Installed files

| File | Path |
|---|---|
| Session wrapper | `/usr/bin/tapwm-session` |
| Login screen entry | `/usr/share/wayland-sessions/tapwm.desktop` |
| Portal config | `/usr/share/xdg-desktop-portal/tapwm-portals.conf` |
| Monitor brightness udev rule (`tap-shell`) | `/usr/lib/udev/rules.d/60-tap-shell.rules` |
| Default wallpaper | `/usr/share/tapwm/wallpaper.jpg` |
| `matugen` templates | `/usr/share/tapwm/matugen/` |

## Version format

| Example version | Meaning |
|---|---|
| `0.9.0~20261224120000.g1234567` | Before release `0.9.0` |
| `0.9.0` | Release tag `v0.9.0` |
| `0.9.0^20261224193437.gc9c40dc` | After `0.9.0`, before `Cargo.toml` bumps to `0.10.0` |

## Copr

Configured with source type SCM and build method `make srpm` via `.copr/Makefile`. `srpm.sh` fetches tags and vendors crates, including any patched from git, so the RPM build runs offline:

```sh
copr-cli build-package tapwm --name tapwm
```

## CI

`.github/workflows/fedora.yml` builds, installs, and starts the packages on Fedora 45:

| When | Build |
|---|---|
| PRs touching `packaging/fedora/`, `.copr/`, or the workflow | Quick: not optimized, no debug info, no tests |
| Nightly on `main`, unless that commit already passed | Full, as Copr does |
| Release tags, and runs started by hand | Full, as Copr does |

Built RPMs stay attached to the run for 90 days.

> **Warning:** PRs that only change dependencies or `assets/` do not build the package, so a break there shows up in the nightly run. Start the workflow by hand on the branch to check sooner.
