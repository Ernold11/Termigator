#!/usr/bin/env bash
# SSH server for the end-to-end checks: `scripts/e2e-sshd.sh [start|stop|status]` (default start).
# Builds the image `termigator-e2e` once, runs the container `tg-e2e` on 127.0.0.1:22300, keeps the
# test key in ~/.cache/termigator-e2e/key. Run the checks with:
#   cargo test -p termigator --test e2e_ssh -- --ignored --test-threads=1
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/termigator-e2e"
NAME=tg-e2e IMAGE=termigator-e2e PORT=22300
case "${1:-start}" in
stop) podman rm -f "$NAME" >/dev/null 2>&1 || true; exit 0 ;;
status) podman ps --filter "name=^$NAME\$" --format '{{.Names}} {{.Status}}'; exit 0 ;;
start) ;;
*) echo "usage: $0 [start|stop|status]" >&2; exit 2 ;;
esac
mkdir -p "$CACHE" && chmod 700 "$CACHE"
[[ -f $CACHE/key ]] || ssh-keygen -q -t ed25519 -N '' -C termigator-e2e -f "$CACHE/key"
# Rebuild when the image definition or the test key changed (labeled with a hash of both).
want="$(cat "$HERE/e2e/Containerfile" "$CACHE/key.pub" | sha256sum | cut -d' ' -f1)"
have="$(podman image inspect -f '{{index .Labels "termigator.e2e.context"}}' "$IMAGE" 2>/dev/null || true)"
if ! podman image exists "$IMAGE" || [[ $have != "$want" ]]; then
    ctx="$(mktemp -d)"; trap 'rm -rf "$ctx"' EXIT
    cp "$HERE/e2e/Containerfile" "$CACHE/key.pub" "$ctx/"
    podman build -q --label "termigator.e2e.context=$want" -t "$IMAGE" "$ctx" >/dev/null
    podman rm -f "$NAME" >/dev/null 2>&1 || true
fi
if [[ -z $(podman ps -q --filter "name=^$NAME\$") ]]; then
    podman rm -f "$NAME" >/dev/null 2>&1 || true
    # Rootless podman sets no_new_privs=1 by default, which blocks `sudo su - func` (the as_user
    # tests) from switching user. Drop it so the test container can use setuid.
    podman run -d --name "$NAME" -p "127.0.0.1:$PORT:2222" --security-opt=no-new-privileges=false "$IMAGE" >/dev/null
fi
for _ in $(seq 50); do
    ssh -q -i "$CACHE/key" -p "$PORT" -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
        -o ControlMaster=no alice@127.0.0.1 true && { echo "tg-e2e ready on 127.0.0.1:$PORT"; exit 0; }
    sleep 0.2
done
echo "tg-e2e did not answer on 127.0.0.1:$PORT" >&2; exit 1
