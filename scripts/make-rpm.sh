#!/usr/bin/env bash
# Builds a Fedora package from the LAST COMMIT (git archive HEAD) with packaging/fedora/termigator.spec,
# inside a Fedora container (podman or docker), then installs it with dnf in a clean container and
# runs the offscreen smoke check.
#
#   scripts/make-rpm.sh            -> target/fedora/termigator-<version>-<release>.fc45.x86_64.rpm (+ smoke-fedora.png)
#   scripts/make-rpm.sh --no-test  build only
#   JOBS=4 scripts/make-rpm.sh     cargo jobs (default 1: the PC stays usable)
#
# Qt 6, KF6 and Rust come from the Fedora repositories; Zig 0.17 (for libghostty-vt) is downloaded and
# checked against its pinned SHA-256, as in make-deb.sh. The package is for this one Fedora release (the
# binary uses private Qt API); other distributions have the AppImage. Caches (cargo, target, Zig,
# ghostty, dnf packages) live in ~/.cache/termigator/fedora.
set -euo pipefail

log() { echo "==> $*" >&2; }

TEST=1
for a in "$@"; do
  case $a in
    --no-test) TEST=0 ;;
    *) echo "usage: $0 [--no-test]" >&2; exit 2 ;;
  esac
done

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FEDORA=45
IMAGE=docker.io/library/fedora:$FEDORA
OUT="$REPO/target/fedora"
CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/termigator/fedora"
CONTAINER=""
for try in podman docker; do
  command -v "$try" >/dev/null 2>&1 && { CONTAINER=$try; break; }
done
[[ -n $CONTAINER ]] || { echo "podman or docker required on PATH" >&2; exit 1; }

# A build of the release tag (HEAD exactly at v<version>) is release 1, any other a git snapshot
# before it (0.git<commit>), as Fedora names snapshots.
VERSION="$(git -C "$REPO" show HEAD:Cargo.toml | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)"
RELEASE=1
git -C "$REPO" describe --exact-match --tags --match "v$VERSION" HEAD >/dev/null 2>&1 ||
  RELEASE="0.git$(git -C "$REPO" rev-parse --short HEAD)"
SRC="$(mktemp -d)"
trap 'rm -rf "$SRC"' EXIT
# RPM's Version allows no hyphen: a pre-release 0.10.0-beta.1 is 0.10.0~beta.1 (sorts before 0.10.0).
VERSION="$(printf %s "$VERSION" | tr - '~')"
log "Exporting git HEAD as termigator-$VERSION.tar.gz"
git -C "$REPO" archive --prefix="termigator-$VERSION/" HEAD | gzip >"$SRC/termigator-$VERSION.tar.gz"
# Packaging tooling, not application code: the worktree copy wins.
sed -e "s/@VERSION@/$VERSION/g" -e "s/@RELEASE@/$RELEASE/g" -e "s/@DATE@/$(LC_ALL=C date '+%a %b %d %Y')/" \
  "$REPO/packaging/fedora/termigator.spec" >"$SRC/termigator.spec"
mkdir -p "$OUT" "$CACHE/dnf"
rm -f "$OUT"/termigator-*.rpm

log "Build container ($CONTAINER, $IMAGE), version $VERSION-$RELEASE"
$CONTAINER run -i --rm -v "$SRC:/src" -v "$OUT:/out" -v "$CACHE:/cache" -v "$CACHE/dnf:/var/cache/libdnf5" \
    -e VERSION="$VERSION" -e CARGO_BUILD_JOBS="${JOBS:-1}" "$IMAGE" bash -s <<'INNER'
set -euo pipefail
log() { echo "==> [build] $*" >&2; }
fetch() {
  curl -fsSL --retry 3 --retry-all-errors -o "$3.part" "$1"
  echo "$2  $3.part" | sha256sum -c --quiet - || { rm -f "$3.part"; echo "$1: checksum mismatch" >&2; exit 1; }
  mv "$3.part" "$3"
}
# Pinned as in make-deb.sh (ziglang.org/download/index.json); Fedora's own Zig is older.
ZIG_VERSION=0.17.1 ZIG_SHA=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a
log "dnf: rpm-build and the spec's BuildRequires (cached under ~/.cache/termigator/fedora/dnf)"
dnf -y -q --setopt=keepcache=True upgrade >/dev/null
dnf -y -q --setopt=keepcache=True install rpm-build curl xz tar >/dev/null
dnf -y -q --setopt=keepcache=True builddep /src/termigator.spec >/dev/null
if [ "$(/cache/zig/zig version 2>/dev/null)" != "$ZIG_VERSION" ]; then
  log "Installing Zig $ZIG_VERSION (for libghostty-vt)"
  rm -rf /cache/zig && mkdir -p /cache/zig
  fetch "https://ziglang.org/download/$ZIG_VERSION/zig-x86_64-linux-$ZIG_VERSION.tar.xz" "$ZIG_SHA" /tmp/zig.tar.xz
  tar -xJf /tmp/zig.tar.xz -C /cache/zig --strip-components=1
fi
export PATH=/cache/zig:$PATH
T=/tmp/rpmbuild
mkdir -p $T/SOURCES
cp "/src/termigator-$VERSION.tar.gz" $T/SOURCES/
# The libghostty-vt release files, fetched and checked by the project's own script (cached).
tar -xzf "/src/termigator-$VERSION.tar.gz" -C /tmp "termigator-$VERSION/scripts/fetch-ghostty.sh"
GHOSTTY_RELEASE_DIR=/cache/ghostty-vt-release "/tmp/termigator-$VERSION/scripts/fetch-ghostty.sh" >/dev/null
cp /cache/ghostty-vt-release/libghostty-vt-*.tar.gz $T/SOURCES/
log "rpmbuild -bb (cargo jobs: $CARGO_BUILD_JOBS)"
# The full log stays in target/fedora/rpmbuild.log; a failure shows its end.
CARGO_HOME=/cache/cargo CARGO_TARGET_DIR=/cache/target \
  rpmbuild -bb --define "_topdir $T" /src/termigator.spec >/out/rpmbuild.log 2>&1 ||
  { tail -40 /out/rpmbuild.log >&2; exit 1; }
grep -E '^(Wrote|warning)' /out/rpmbuild.log >&2 || true
cp $T/RPMS/x86_64/termigator-*.rpm /out/
INNER
PKG="$(ls "$OUT"/termigator-*.rpm 2>/dev/null || true)"
[[ -n $PKG ]] || { echo "rpmbuild left no package in $OUT" >&2; exit 1; }
ls -lh "$PKG"

if ((!TEST)); then
  log "Skipping install/smoke test (--no-test)"
  exit 0
fi

log "Smoke test: clean Fedora $FEDORA container, dnf install, LookCheck offscreen"
SHOT=smoke-fedora.png
rm -f "$OUT/$SHOT"
$CONTAINER run --rm -v "$OUT:/out" -v "$CACHE/dnf:/var/cache/libdnf5" \
    -e PKG="${PKG##*/}" -e QT_QPA_PLATFORM=offscreen -e QT_QUICK_BACKEND=software -e HOME=/root \
    -e XDG_CURRENT_DESKTOP=X-Cinnamon -e TERMIGATOR_CONFIG_DIR=/tmp/c -e TERMIGATOR_CONTROL_SOCKET=/tmp/s.sock \
    -e TERMIGATOR_SMOKE_TEST="/out/$SHOT" "$IMAGE" bash -c '
        set -e
        dnf -y -q --setopt=keepcache=True install "/out/$PKG" >/dev/null
        rc=0
        timeout 60 termigator --smoke-check=shell/LookCheck.qml </dev/null >/tmp/smoke.log 2>&1 || rc=$?
        grep -v "does not support" /tmp/smoke.log | head -8 || true
        [ "$rc" = 0 ] || { echo "termigator exited with $rc" >&2; exit 1; }
        test -s "$TERMIGATOR_SMOKE_TEST"'
log "Smoke test passed"
ls -lh "$OUT/$SHOT"
