#!/usr/bin/env bash
# Adds the Windows files to the GitHub draft release that .github/workflows/release.yml made for
# the tag v<version>, ready for the in-app updater:
#   1. signs termigator-<v>-setup.exe (scripts/sign-windows-update.sh -> .minisig),
#   2. uploads the installer, its signature and termigator-<v>-windows-sources.tar,
#   3. replaces SHA256SUMS with one that lists every file of the release (sorted by name).
# Run it on the machine with the signing key, after copying the two files built on Windows
# (scripts/make-windows-installer.ps1) into target/windows/. Needs gh (logged in) and sha256sum.
#
#   scripts/publish-windows.sh            # version from Cargo.toml
#   scripts/publish-windows.sh 0.6.0
#
# Nothing is published: the release stays a draft until someone presses Publish. Once it is
# published, every Windows installation made by the installer offers the update (Help -> Check for
# Updates, or the banner at the daily check).
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO"
die() { printf 'publish-windows.sh: %s\n' "$*" >&2; exit 1; }

ver=${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}
tag="v$ver"
setup="target/windows/termigator-$ver-setup.exe"
sources="target/windows/termigator-$ver-windows-sources.tar"
command -v gh >/dev/null || die "gh (GitHub CLI) not found"
[[ -f $setup ]] || die "missing $setup (copy it from the Windows build)"
[[ -f $sources ]] || die "missing $sources (copy it from the Windows build)"

draft=$(gh release view "$tag" --json isDraft --jq .isDraft 2>/dev/null) || die "no release $tag on GitHub (push the tag first: release.yml makes the draft)"
[[ $draft == true ]] || die "$tag is already published; files of a published release are not replaced by this script"

scripts/sign-windows-update.sh "$setup"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
gh release download "$tag" --pattern SHA256SUMS --dir "$work" || die "the draft has no SHA256SUMS"
for f in "$setup" "$setup.minisig" "$sources"; do
    n=$(basename "$f")
    grep -v "  $n\$" "$work/SHA256SUMS" >"$work/sums" || true
    (cd "$(dirname "$f")" && sha256sum -- "$n") >>"$work/sums"
    mv "$work/sums" "$work/SHA256SUMS"
done
LC_ALL=C sort -k2 -o "$work/SHA256SUMS" "$work/SHA256SUMS"
cat "$work/SHA256SUMS"

gh release upload "$tag" "$setup" "$setup.minisig" "$sources" "$work/SHA256SUMS" --clobber
echo "-> $tag (draft): $(basename "$setup"), its .minisig, $(basename "$sources"), SHA256SUMS"
echo "Check the draft, then Publish: Windows installations then offer $ver as an update."
