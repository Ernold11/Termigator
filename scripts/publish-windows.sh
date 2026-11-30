#!/usr/bin/env bash
# Prepares the Windows files for the GitHub draft release that .github/workflows/release.yml made
# for the tag v<version>, ready for the in-app updater:
#   1. signs termigator-<v>-setup.exe (scripts/sign-windows-update.sh -> .minisig),
#   2. makes a SHA256SUMS that lists every file of the release (the draft's own plus the Windows
#      files, sorted by name),
#   3. with gh (GitHub CLI, logged in): uploads the installer, its signature, the sources archive
#      and the new SHA256SUMS to the draft. Without gh (or with --no-upload): puts those four files
#      into target/windows/upload/ for you to add to the draft in the browser (Edit -> drop the
#      files; delete the draft's old SHA256SUMS first).
# Run it on the machine with the signing key, after copying the two files built on Windows
# (scripts/make-windows-installer.ps1) into target/windows/. Without gh, also download the draft's
# SHA256SUMS (browser: the draft -> Assets -> SHA256SUMS) into target/windows/.
#
#   scripts/publish-windows.sh [--no-upload] [<version>]     # version: default from Cargo.toml
#
# Nothing is published: the release stays a draft until someone presses Publish. Once it is
# published, every Windows installation made by the installer offers the update (Help -> Check for
# Updates, or the banner at the daily check).
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO"
die() { printf 'publish-windows.sh: %s\n' "$*" >&2; exit 1; }

upload=1
if [[ ${1:-} == --no-upload ]]; then
    upload=0
    shift
fi
command -v gh >/dev/null || upload=0
ver=${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}
tag="v$ver"
setup="target/windows/termigator-$ver-setup.exe"
sources="target/windows/termigator-$ver-windows-sources.tar"
[[ -f $setup ]] || die "missing $setup (copy it from the Windows build)"
[[ -f $sources ]] || die "missing $sources (copy it from the Windows build)"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if ((upload)); then
    draft=$(gh release view "$tag" --json isDraft --jq .isDraft 2>/dev/null) || die "no release $tag on GitHub (push the tag first: release.yml makes the draft)"
    [[ $draft == true ]] || die "$tag is already published; files of a published release are not replaced by this script"
    gh release download "$tag" --pattern SHA256SUMS --dir "$work" || die "the draft has no SHA256SUMS"
else
    [[ -f target/windows/SHA256SUMS ]] || die "no gh: download the draft's SHA256SUMS (browser: release $tag -> Assets) into target/windows/ first"
    cp target/windows/SHA256SUMS "$work/SHA256SUMS"
fi

scripts/sign-windows-update.sh "$setup"

for f in "$setup" "$setup.minisig" "$sources"; do
    n=$(basename "$f")
    grep -v "  $n\$" "$work/SHA256SUMS" >"$work/sums" || true
    (cd "$(dirname "$f")" && sha256sum -- "$n") >>"$work/sums"
    mv "$work/sums" "$work/SHA256SUMS"
done
LC_ALL=C sort -k2 -o "$work/SHA256SUMS" "$work/SHA256SUMS"
cat "$work/SHA256SUMS"

if ((upload)); then
    gh release upload "$tag" "$setup" "$setup.minisig" "$sources" "$work/SHA256SUMS" --clobber
    echo "-> $tag (draft): $(basename "$setup"), its .minisig, $(basename "$sources"), SHA256SUMS"
else
    out=target/windows/upload
    rm -rf "$out"
    mkdir -p "$out"
    cp "$setup" "$setup.minisig" "$sources" "$work/SHA256SUMS" "$out/"
    echo "-> $out: add these 4 files to the draft $tag in the browser (delete its old SHA256SUMS first):"
    ls -1 "$out" | sed 's/^/     /'
fi
echo "Check the draft, then Publish: Windows installations then offer $ver as an update."
