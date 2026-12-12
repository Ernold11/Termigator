#!/usr/bin/env bash
# Builds Termigator.app and a DMG on macOS, with KDE Craft's Qt 6 / KF6 as on Windows
# (Kirigami + org.kde.desktop, UI as on Linux). For Apple Silicon (the packages are arm64 only;
# Craft's binaries are per architecture, so no universal binary).
#
#   CRAFT_ROOT=~/CraftRoot SHARE=/path/to/share scripts/make-macos.sh [out-dir]
#
# Needs: Xcode command line tools, Rust, KDE Craft with qttools (macdeployqt), kde/frameworks/tier1/kirigami and
# kde/frameworks/tier3/qqc2-desktop-style (plus kcolorscheme, kiconthemes, breeze-icons for the fixed
# Breeze look), network once for scripts/fetch-ghostty.sh --macos.
# SHARE (optional): the Breeze colour schemes, fonts and dark icons and the Qt / KF6 licence texts,
# made on Arch Linux by `scripts/windows-share.sh <dir> --macos` (`--data-only`: no licences);
# without it the app falls back to Qt's palette. Python 3.10+ for the Rust licence list.
#
# Signing: ad-hoc by default (runs on Apple Silicon; Gatekeeper still warns on first open).
# MACOS_SIGN_IDENTITY="Developer ID Application: …" signs with the hardened runtime and
# MACOS_NOTARY_PROFILE=<xcrun notarytool keychain profile> then notarizes and staples the DMG.
# Neither secret lives in the repository: both stay in the Mac's keychain.
set -euo pipefail

[[ $(uname -s) == Darwin ]] || { echo "make-macos.sh runs on macOS" >&2; exit 1; }
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
craft="${CRAFT_ROOT:-$HOME/CraftRoot}"
out="${1:-$repo/target/macos}"
arch=$(uname -m) # arm64 | x86_64
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$repo/Cargo.toml" | head -1)
log() { echo "==> $*" >&2; }
need() { [[ -e $1 ]] || { echo "missing: $1 ($2)" >&2; exit 1; }; }

need "$craft/bin/qmake" "KDE Craft: CRAFT_ROOT"
need "$craft/bin/macdeployqt" "craft qttools (macdeployqt)"
need "$craft/qml/org/kde/kirigami" "craft kde/frameworks/tier1/kirigami"
need "$craft/qml/org/kde/desktop" "craft kde/frameworks/tier3/qqc2-desktop-style"
compgen -G "$craft/plugins/styles/breeze*" >/dev/null || need "$craft/plugins/styles/breeze*" "craft kde/plasma/breeze"

log "libghostty-vt (Apple XCFramework, no Zig)"
export GHOSTTY_RELEASE_DIR="${GHOSTTY_RELEASE_DIR:-$HOME/.cache/ghostty-vt-release}"
"$repo/scripts/fetch-ghostty.sh" --macos >/dev/null

log "cargo build --release (Qt from $craft)"
export QMAKE="$craft/bin/qmake"
# A separate target dir: the Craft Qt must not mix with another Qt's build artefacts.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$repo/target/macos-build}"
cargo build --release --locked -p termigator --manifest-path "$repo/Cargo.toml"
bin="$CARGO_TARGET_DIR/release/termigator"

stage="$out/stage"
app="$stage/Termigator.app"
log "bundle $app"
rm -rf "$stage"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$app/Contents/PlugIns"
cp "$bin" "$app/Contents/MacOS/termigator"
# CFBundleVersion takes numbers only: a pre-release 0.10.0-beta.1 is bundle version 0.10.0.
sed -e "s/@VERSION@/$version/g" -e "s/@BUNDLE_VERSION@/${version%%-*}/g" "$repo/packaging/macos/Info.plist" >"$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist" >/dev/null

iconset="$out/termigator.iconset"
rm -rf "$iconset" && mkdir -p "$iconset"
for pair in 16x16:16 16x16@2x:32 32x32:32 32x32@2x:64 128x128:128 128x128@2x:256 \
    256x256:256 256x256@2x:512 512x512:512; do
    cp "$repo/assets/icons/termigator-${pair#*:}.png" "$iconset/icon_${pair%%:*}.png"
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/termigator.icns"

# Kirigami's desktop platform (kf6/kirigami, from qqc2-desktop-style), the Breeze widget style (the
# look on Linux; without it org.kde.desktop draws with the macOS style) and the offscreen platform
# (the smoke test): macdeployqt links them to the bundled libraries through -executable. KDE builds
# its plugins as .so, Qt as .dylib. Only Kirigami's of the KF6 plugins: the rest of plugins/kf6
# (KIO workers and the like, which Breeze's own dependencies install) would bring KIO, Solid,
# KService, ... into the bundle.
extra=()
need "$craft/plugins/kf6/kirigami" "craft kde/frameworks/tier3/qqc2-desktop-style"
mkdir -p "$app/Contents/PlugIns/kf6" "$app/Contents/PlugIns/platforms" "$app/Contents/PlugIns/styles"
cp -R "$craft/plugins/kf6/kirigami" "$app/Contents/PlugIns/kf6/"
cp "$craft/plugins/platforms/libqoffscreen.dylib" "$app/Contents/PlugIns/platforms/"
cp "$craft"/plugins/styles/breeze* "$app/Contents/PlugIns/styles/"
while IFS= read -r -d '' lib; do extra+=("-executable=$lib"); done \
    < <(find "$app/Contents/PlugIns" \( -name '*.dylib' -o -name '*.so' \) -print0)

# The Quick Controls style is chosen at run time, so no QML file imports it: a stub that does lets
# qmlimportscanner (inside macdeployqt) deploy it with the rest.
stub="$out/style-imports"
rm -rf "$stub" && mkdir -p "$stub"
printf 'import QtQuick\nimport org.kde.desktop\nimport org.kde.kirigami\nItem {}\n' >"$stub/Styles.qml"

log "macdeployqt (Qt, QML modules, Craft libraries)"
"$craft/bin/macdeployqt" "$app" -always-overwrite \
    -qmldir="$repo/crates/termigator/qml" -qmldir="$stub" \
    -qmlimport="$craft/qml" -libpath="$craft/lib" ${extra[@]+"${extra[@]}"} # bash 3.2: empty array + set -u

if [[ -n ${SHARE:-} ]]; then
    need "$SHARE/color-schemes" "scripts/windows-share.sh <dir> --macos"
    log "share data from $SHARE"
    mkdir -p "$app/Contents/Resources/share"
    cp -R "$SHARE/color-schemes" "$SHARE/fonts" "$SHARE/icons" "$app/Contents/Resources/share/"
else
    log "no SHARE: no Breeze colour schemes / fonts / dark icons in the bundle"
fi
# Licences: ours and the Rust crates' (collected here, for this target) and the Qt / KF6 projects'
# (from SHARE, `windows-share.sh --macos`).
lic="$app/Contents/Resources/licenses"
mkdir -p "$lic/termigator"
cp "$repo/LICENSE" "$lic/termigator/"
python3 -I "$repo/scripts/third-party-licenses.py" rust "$lic/termigator/THIRD-PARTY-RUST.txt"
if [[ -n ${SHARE:-} && -d $SHARE/licenses/packages ]]; then
    cp -R "$SHARE/licenses/packages" "$lic/"
    if [[ -f $SHARE/upstream-sources.txt ]]; then cp "$SHARE/upstream-sources.txt" "$lic/"; fi
else
    log "no SHARE licences (scripts/windows-share.sh <dir> --macos): Qt / KF6 licence texts missing"
fi
# Sources (LGPL / GPL) of everything from Craft in the bundle, in the versions shipped, and of
# share's Linux data: an archive to publish next to the DMG; SOURCES.txt in the app says so.
sources_tar="Termigator-$version-macos-$arch-sources.tar"
rm -rf "$out/sources"
share_sources=()
if [[ -n ${SHARE:-} && -f $SHARE/upstream-sources.txt ]]; then
    share_sources=(--share-sources "$SHARE/upstream-sources.txt")
fi
log "sources of the Craft packages in the bundle (craft --fetch)"
SOURCES_ARCHIVE="$sources_tar" python3 -I "$repo/scripts/third-party-licenses.py" craft-sources \
    "$app" "$out/sources" --craft "$craft" --macos ${share_sources[@]+"${share_sources[@]}"}
cp "$out/sources/SOURCES.txt" "$lic/SOURCES.txt"
# Every Craft package in the bundle has its licence texts (make-windows-installer.ps1 checks the
# same per DLL): Craft's name, or the Arch name windows-share.sh took the texts from.
missing=()
while IFS=$'\t' read -r pkg _; do
    [[ $pkg =~ ^[a-z0-9_-]+/[A-Za-z0-9._+/-]+$ ]] || continue
    name=${pkg##*/}
    case $name in
        qtbase | qtdeclarative | qtsvg | qttools) name=qt6-${name#qt} ;;
        glib) name=glib2 ;;
        libbzip2) name=bzip2 ;;
        liblzma) name=xz ;;
        libzstd) name=zstd ;;
        freetype) name=freetype2 ;;
        libfftw) name=fftw ;;
    esac
    [[ -d $lic/packages/$name ]] || missing+=("$pkg ($name)")
done <"$lic/SOURCES.txt"
if ((${#missing[@]})); then
    printf 'no licence texts for (add them to windows-share.sh --macos):\n' >&2
    printf '  %s\n' "${missing[@]}" >&2
    exit 1
fi
tar -cf "$out/$sources_tar" -C "$out" sources

# macdeployqt rewrote the binaries, so any signature they had is gone: sign the bundle again.
if [[ -n ${MACOS_SIGN_IDENTITY:-} ]]; then
    log "codesign (Developer ID, hardened runtime)"
    codesign --force --deep --timestamp --options runtime \
        --entitlements "$repo/packaging/macos/termigator.entitlements" \
        --sign "$MACOS_SIGN_IDENTITY" "$app"
else
    log "codesign (ad-hoc)"
    codesign --force --deep --sign - "$app"
fi
codesign --verify --deep --strict "$app"

dmg="$out/Termigator-$version-macos-$arch.dmg"
log "dmg $dmg"
mkdir -p "$stage/dmg"
mv "$app" "$stage/dmg/"
ln -s /Applications "$stage/dmg/Applications"
rm -f "$dmg"
hdiutil create -volname "Termigator $version" -srcfolder "$stage/dmg" -ov -format UDZO "$dmg" >/dev/null
if [[ -n ${MACOS_SIGN_IDENTITY:-} ]]; then
    codesign --force --timestamp --sign "$MACOS_SIGN_IDENTITY" "$dmg"
fi
if [[ -n ${MACOS_NOTARY_PROFILE:-} ]]; then
    [[ -n ${MACOS_SIGN_IDENTITY:-} ]] || { echo "notarization needs MACOS_SIGN_IDENTITY" >&2; exit 1; }
    log "notarytool submit (waits for Apple)"
    xcrun notarytool submit "$dmg" --keychain-profile "$MACOS_NOTARY_PROFILE" --wait
    xcrun stapler staple "$dmg"
fi
(cd "$out" && shasum -a 256 "${dmg##*/}" "$sources_tar" >"${dmg##*/}.sha256")
echo "app: $stage/dmg/Termigator.app"
echo "dmg: $dmg"
echo "sources: $out/$sources_tar (publish next to the DMG)"
