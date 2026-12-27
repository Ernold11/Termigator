# Fedora package. Built by scripts/make-rpm.sh from a `git archive` tarball of HEAD; that script fills
# in @VERSION@, @RELEASE@ and @DATE@. Standalone: put termigator-<version>.tar.gz (prefix
# termigator-<version>/) and the two libghostty-vt release files (Source1, Source2) in SOURCES, put
# Zig 0.17.x on PATH and run `rpmbuild -bb`; cargo fetches the crates, so %build needs the network.

%global ghostty 1.0.1
# No debuginfo split: it doubles the build for a package nobody debugs from the RPM.
%global debug_package %{nil}
# Fedora's LTO flags would reach the C++ bridge (cc crate) as GCC bytecode the Rust link cannot use.
%global _lto_cflags %{nil}

Name:           termigator
Version:        @VERSION@
Release:        @RELEASE@%{?dist}
Summary:        Connection manager with a built-in terminal and file transfers
License:        MIT
URL:            https://github.com/Ernold11/Termigator
Source0:        %{name}-%{version}.tar.gz
# The pinned libghostty-vt release the terminal engine builds from (GHOSTTY.lock of ghostty-vt-sys);
# scripts/fetch-ghostty.sh checks their SHA-256 in %%build.
Source1:        https://release.files.ghostty.org/libghostty-vt/%{ghostty}/libghostty-vt-%{ghostty}.tar.gz
Source2:        https://release.files.ghostty.org/libghostty-vt/%{ghostty}/libghostty-vt-%{ghostty}-deps.tar.gz
ExclusiveArch:  x86_64

BuildRequires:  cargo rust gcc-c++ clang lld cmake git python3
BuildRequires:  qt6-qtbase-devel qt6-qtbase-private-devel qt6-qtdeclarative-devel
BuildRequires:  kf6-kirigami-devel kf6-kcolorscheme-devel kf6-kiconthemes-devel kf6-breeze-icons-devel
BuildRequires:  kf6-knotifications-devel kf6-kglobalaccel-devel kf6-kwindowsystem-devel kf6-kconfig-devel
BuildRequires:  kf6-kguiaddons-devel kf6-kcoreaddons-devel kf6-kwidgetsaddons-devel

# The libraries come in through their sonames; QML modules are loaded at run time and need naming.
Requires:       qt6-qtdeclarative qt6-qtsvg qt6-qt5compat qt6-qtwayland
Requires:       kf6-kirigami kf6-qqc2-desktop-style kf6-kdeclarative kf6-ksvg breeze-icon-theme
# Nothing else pulls a font in: a bare system shows boxes instead of text.
Requires:       default-fonts-core-sans
Recommends:     openssh-clients sshpass
Suggests:       plasma-breeze konsole freerdp tigervnc

%description
Manage SSH, RDP, VNC, telnet and serial connections in one window. Termigator
includes a terminal powered by Ghostty's engine with Konsole colour schemes,
a host tree with folders, an SFTP file panel, tunnels, snippets and MultiExec.
Made for KDE Plasma, it works on other Linux desktops too.

%prep
%autosetup -n %{name}-%{version}

%build
# The release files rpmbuild was given (Source1, Source2): fetch-ghostty.sh checks and uses them.
export GHOSTTY_RELEASE_DIR=%{_sourcedir}
scripts/fetch-ghostty.sh
# A reused target dir has served stale plugin.qmltypes to qmlcachegen (see make-deb.sh).
cargo clean --release -p termigator
cargo build --release --locked -p termigator
# Licences of the Rust crates and libghostty-vt linked into the binary.
python3 -I scripts/third-party-licenses.py rust THIRD-PARTY-RUST.txt

%install
install -Dm755 "${CARGO_TARGET_DIR:-target}/release/termigator" %{buildroot}%{_bindir}/termigator
sed '/^#!/d' termigator.desktop | install -Dm644 /dev/stdin %{buildroot}%{_datadir}/applications/termigator.desktop
for f in assets/icons/termigator-*.png; do
    s=${f##*-}; s=${s%%.png}
    install -Dm644 "$f" %{buildroot}%{_datadir}/icons/hicolor/${s}x${s}/apps/termigator.png
done

%files
%license LICENSE LICENSES/*.txt THIRD-PARTY-RUST.txt
%{_bindir}/termigator
%{_datadir}/applications/termigator.desktop
%{_datadir}/icons/hicolor/*/apps/termigator.png

%changelog
* @DATE@ Ernold11 <41105075+Ernold11@users.noreply.github.com> - @VERSION@-@RELEASE@
- Built from git by scripts/make-rpm.sh.
