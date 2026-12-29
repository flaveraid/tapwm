# Build this with packaging/fedora/srpm.sh, which fills in the version and packs the
# sources. See docs/packaging.md.

# There is no changelog to take the date of the files from.
%global source_date_epoch_from_changelog 0

Name:           tapwm
Version:        0
Release:        1%{?dist}
Summary:        Touch-first scrolling Wayland compositor for tablets

# tapwm itself is MIT, and the wallpaper CC0-1.0. The rest is what the Rust libraries that
# are built into it use; LICENSE.dependencies lists them one by one.
%global libraries_license Apache-2.0 AND BSD-2-Clause AND BSD-3-Clause AND ISC AND MIT AND Unicode-3.0 AND Zlib AND (0BSD OR MIT OR Apache-2.0) AND (Apache-2.0 OR MIT) AND (Apache-2.0 OR MIT OR Unlicense) AND (BSD-3-Clause OR Apache-2.0) AND (Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT) AND (BSD-2-Clause OR Apache-2.0 OR MIT) AND (MIT OR Apache-2.0 OR Zlib) AND (MIT OR Unlicense)
License:        %{libraries_license} AND CC0-1.0
URL:            https://github.com/flaveraid/tapwm
Source0:        %{name}-%{version}.tar.gz
# The Rust libraries, because the build has no network
Source1:        %{name}-%{version}-vendor.tar.zst

# What the Surface and most other tablets have, and what it has been built for
ExclusiveArch:  x86_64 aarch64

BuildRequires:  cargo-rpm-macros >= 25
# The tests paint names, which needs a font
BuildRequires:  default-fonts-core-sans
# And some talk to apps with a tray icon
BuildRequires:  dbus-daemon
BuildRequires:  xorg-x11-server-Xvfb
BuildRequires:  gcc
BuildRequires:  pam-devel
BuildRequires:  xkeyboard-config
BuildRequires:  zstd
BuildRequires:  pkgconfig(egl)
BuildRequires:  pkgconfig(gbm)
BuildRequires:  pkgconfig(libdrm)
BuildRequires:  pkgconfig(libinput)
BuildRequires:  pkgconfig(libseat)
BuildRequires:  pkgconfig(libudev)
BuildRequires:  pkgconfig(pixman-1)
BuildRequires:  pkgconfig(wayland-server)
BuildRequires:  pkgconfig(xkbcommon)

# Opened while running, so rpm does not see that they are needed
Requires:       libglvnd-egl%{?_isa}
Requires:       libglvnd-gles%{?_isa}
Requires:       mesa-dri-drivers%{?_isa}
# The same, when tapwm runs in a window
Requires:       libwayland-client%{?_isa}
Requires:       libwayland-egl%{?_isa}
Requires:       xkeyboard-config
# Without this, programs that D-Bus starts do not find the screen
Requires:       /usr/bin/dbus-update-activation-environment

# The programs in the default settings. tapwm runs without them.
Recommends:     tapboard
Recommends:     tap-settings
Recommends:     foot
Recommends:     fuzzel
Recommends:     swaylock
Recommends:     xwayland-satellite
# Turning the screen along with the tablet
Recommends:     iio-sensor-proxy
# The names in the overview
Recommends:     default-fonts-core-sans
# File pickers, dark mode and screen sharing
Recommends:     xdg-desktop-portal-gtk
Recommends:     xdg-desktop-portal-wlr

%description
tapwm is a Wayland compositor made for touch. Each window fills the screen, and
windows sit side by side on a strip that you move along with three fingers. It
is an early prototype.

%package -n tapboard
Summary:        On-screen keyboard for Wayland compositors
# The font that is built into it is DejaVu Sans, and the word lists are from wordfreq
License:        %{libraries_license} AND Bitstream-Vera AND LicenseRef-Fedora-Public-Domain AND CC-BY-SA-4.0
Requires:       xkeyboard-config
# What is on its keys looks better than in the built-in one
Recommends:     default-fonts-core-sans

%description -n tapboard
tapboard is an on-screen keyboard for Wayland compositors that have the
layer-shell and virtual-keyboard protocols, such as tapwm and Sway.

%package -n tap-shell
Summary:        Gesture bar and lock screen for tapwm
# They talk in a way that can change with each version
Requires:       tapwm%{?_isa} = %{version}-%{release}
# For /etc/pam.d/login, which is how tap-lock checks passwords
Requires:       pam
Requires:       util-linux
# The names on the bar
Recommends:     default-fonts-core-sans
# Opens the pages of networks to sign in on
Recommends:     xdg-utils
# Volume, and the brightness of external monitors, in the panel
Recommends:     wireplumber
Recommends:     ddcutil

%description -n tap-shell
tap-shell is a bar for the bottom of the screen in tapwm. It is a map of the
windows, to slide along, and shows previews of them. tap-lock is a lock screen
with the same look. tap-progress shows on the bar how far programs in a terminal
are.

%package -n tap-settings
Summary:        Settings app for tapwm
# It knows the settings of this version
Requires:       tapwm%{?_isa} = %{version}-%{release}
Recommends:     default-fonts-core-sans
# Opens the installation guide
Recommends:     xdg-utils
# Shows the wallpaper that is chosen in it
Recommends:     tap-shell

%description -n tap-settings
tap-settings changes the settings of tapwm, tap-shell and tapboard, and the
wallpaper. It is made for touch.

%prep
%autosetup -a1
%cargo_prep -v vendor
# The files in the source are for an installation by hand
sed -i 's|/usr/local/bin/|%{_bindir}/|' assets/tapwm.desktop

%build
%cargo_build
%{cargo_license_summary}
%{cargo_license} > LICENSE.dependencies
%{cargo_vendor_manifest}

%install
install -Dpm755 target/rpm/tapwm target/rpm/tapboard target/rpm/tap-shell target/rpm/tap-settings target/rpm/tap-lock target/rpm/tap-progress target/rpm/tap-profile assets/tapwm-session -t %{buildroot}%{_bindir}
install -Dpm644 assets/tapwm.desktop -t %{buildroot}%{_datadir}/wayland-sessions
install -Dpm644 assets/tap-settings.desktop -t %{buildroot}%{_datadir}/applications
install -Dpm644 assets/tap-settings.svg -t %{buildroot}%{_datadir}/icons/hicolor/scalable/apps
install -Dpm644 tap-lock/assets/pam.conf %{buildroot}%{_sysconfdir}/pam.d/tap-lock
install -Dpm644 assets/tapwm-portals.conf -t %{buildroot}%{_datadir}/xdg-desktop-portal
# programs.toml is not in /etc/tapwm because it would turn the limits on
install -Dpm644 assets/wallpaper.jpg assets/programs.toml -t %{buildroot}%{_datadir}/tapwm
install -Dpm644 assets/matugen/tapwm.toml tapui/assets/matugen/tap-shell.toml tapboard/assets/matugen/tapboard.toml -t %{buildroot}%{_datadir}/tapwm/matugen

%check
# Optimizing the test programs as a whole would take long and test nothing more
export CARGO_PROFILE_RPM_LTO=off
%cargo_test -- --workspace

%files
%license LICENSE LICENSE.dependencies cargo-vendor.txt
%doc README.md docs
%{_bindir}/tapwm
%{_bindir}/tapwm-session
%{_bindir}/tap-profile
%{_datadir}/tapwm/
%{_datadir}/wayland-sessions/tapwm.desktop
%dir %{_datadir}/xdg-desktop-portal
%{_datadir}/xdg-desktop-portal/tapwm-portals.conf

%files -n tapboard
%license LICENSE LICENSE.dependencies cargo-vendor.txt
%license tapboard/assets/DejaVuSans-LICENSE.txt
%license tap-keyboard/assets/words/LICENSE.md
%doc tapboard/README.md
%{_bindir}/tapboard

%files -n tap-shell
%license LICENSE LICENSE.dependencies cargo-vendor.txt
%{_bindir}/tap-shell
%{_bindir}/tap-lock
%{_bindir}/tap-progress
%config(noreplace) %{_sysconfdir}/pam.d/tap-lock

%files -n tap-settings
%license LICENSE LICENSE.dependencies cargo-vendor.txt
%{_bindir}/tap-settings
%{_datadir}/applications/tap-settings.desktop
%{_datadir}/icons/hicolor/scalable/apps/tap-settings.svg
