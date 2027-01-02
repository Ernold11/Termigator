#!/usr/bin/env bash
# Run scripts/e2e-sshd.sh first, then bash scripts/ci-e2e.sh test.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

setup() {
    # Qt needs lld rather than ld.bfd; Ghostty needs Zig and its pinned release files.
    pacman -Syu --noconfirm --needed \
        nodejs git base-devel pkgconf lld rustup zig \
        qt6-base qt6-declarative qt6-wayland \
        kirigami kirigami-addons qqc2-desktop-style breeze ttf-dejavu \
        openssh socat sshpass busybox inetutils screen picocom openbsd-netcat zsh freerdp xorg-server-xvfb
    local rust
    rust=$(sed -n 's/^RUST_TOOLCHAIN=//p' scripts/make-deb.sh)
    rustup toolchain install "$rust" --profile minimal -c clippy,rustfmt
    rustup default "$rust"
    scripts/fetch-ghostty.sh
}

case "${1:-test}" in
    setup) setup ;;
    test)
        key="${XDG_CACHE_HOME:-$HOME/.cache}/termigator-e2e/key"
        [[ -f $key ]] || { echo 'Missing test key; run scripts/e2e-sshd.sh first.' >&2; exit 1; }
        exec podman run --rm --network host --workdir /src \
            -v "$PWD:/src:ro" -v "$key:/root/.cache/termigator-e2e/key:ro" \
            -e TERMIGATOR_E2E_HOST=127.0.0.1 \
            docker.io/library/archlinux:latest bash scripts/ci-e2e.sh inside
        ;;
    inside)
        setup
        # /src is read-only, and the build writes crates/termigator/.qmlls.ini beside the code.
        mkdir /work
        tar -C /src --exclude=./target -cf - . | tar -C /work -xf -
        # From /: in a mounted worktree git stops at its .git file.
        (cd / && git config --global --add safe.directory /work)
        cd /work
        export PATH=$HOME/.cargo/bin:$PATH
        export GHOSTTY_RELEASE_DIR="$HOME/.cache/ghostty-vt-release" QT_QPA_PLATFORM=offscreen
        export CARGO_TARGET_DIR=/tmp/termigator-target CARGO_PROFILE_DEV_DEBUG=line-tables-only CARGO_INCREMENTAL=0
        # At most 8 threads: cargo counts only the CPUs it may use.
        exec nice -n 15 ionice -c3 taskset -c 0-7 cargo test -p termigator --test e2e_ssh -- --ignored --test-threads=1
        ;;
    *) echo "usage: $0 [test|setup]" >&2; exit 2 ;;
esac
