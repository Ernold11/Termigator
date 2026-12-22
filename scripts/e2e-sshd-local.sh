#!/usr/bin/env bash
# Local SSH server for the end-to-end checks: `scripts/e2e-sshd-local.sh [start|stop|status]`
# (default start). A lighter alternative to the tg-e2e container (`scripts/e2e-sshd.sh`), for
# hosts without podman. Runs an unprivileged sshd as the current user on 127.0.0.1:22300 with
# state in /tmp/tge2e-local (host key, authorized_keys, pid file, log); the test key is the same
# ~/.cache/termigator-e2e/key used by e2e-sshd.sh. Run the checks with:
#   TERMIGATOR_E2E_LOCAL=1 cargo test -p termigator --test e2e_ssh -- --ignored --test-threads=1
#
# User: sshd can only log in the user it runs as, so there is no `alice` here. The test's local
# mode (TERMIGATOR_E2E_LOCAL) uses the current user's name instead — the container-only `alice`
# stays on the podman path — and the server accepts the shared test key for that user.
set -euo pipefail
CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/termigator-e2e"
DIR=/tmp/tge2e-local PORT=22300
PIDFILE="$DIR/sshd.pid"
SSHD="$(command -v sshd 2>/dev/null || command -v /usr/sbin/sshd || true)"
cleanup_dir() {
    if [[ -d $DIR ]]; then
        find "$DIR" -mindepth 1 -delete
        rmdir "$DIR"
    fi
}
running() {
    [[ -f $PIDFILE ]] && kill -0 "$(cat "$PIDFILE")" 2>/dev/null
}
case "${1:-start}" in
stop)
    if [[ -f $PIDFILE ]]; then
        pid="$(cat "$PIDFILE")"
        if kill -0 "$pid" 2>/dev/null; then
            kill "$pid"
            for _ in $(seq 50); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
        fi
    fi
    cleanup_dir
    exit 0
    ;;
status)
    if running; then echo "tge2e-local running (pid $(cat "$PIDFILE")) on 127.0.0.1:$PORT"
    else echo "tge2e-local stopped"; fi
    exit 0
    ;;
start) ;;
*) echo "usage: $0 [start|stop|status]" >&2; exit 2 ;;
esac
if running; then echo "tge2e-local ready on 127.0.0.1:$PORT"; exit 0; fi
[[ -n $SSHD ]] || { echo "sshd not found" >&2; exit 1; }
mkdir -p "$CACHE" && chmod 700 "$CACHE"
[[ -f $CACHE/key ]] || ssh-keygen -q -t ed25519 -N '' -C termigator-e2e -f "$CACHE/key"
cleanup_dir
mkdir -m 700 "$DIR"
ssh-keygen -q -t ed25519 -N '' -C tge2e-local -f "$DIR/host_key"
cp "$CACHE/key.pub" "$DIR/authorized_keys"
chmod 600 "$DIR/authorized_keys"
cat >"$DIR/sshd_config" <<EOF
Port $PORT
ListenAddress 127.0.0.1
HostKey $DIR/host_key
PidFile $PIDFILE
AuthorizedKeysFile $DIR/authorized_keys
StrictModes no
UsePAM no
UseDNS no
PasswordAuthentication no
KbdInteractiveAuthentication no
PubkeyAuthentication yes
PermitRootLogin no
AllowUsers $(id -un)
Subsystem sftp internal-sftp
LogLevel VERBOSE
EOF
trap '[[ -f $PIDFILE ]] || cleanup_dir' EXIT
"$SSHD" -f "$DIR/sshd_config" -E "$DIR/sshd.log"
for _ in $(seq 50); do
    [[ -f $PIDFILE ]] || { sleep 0.2; continue; }
    ssh -q -i "$CACHE/key" -p "$PORT" -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
        -o ControlMaster=no "$(id -un)@127.0.0.1" true && { echo "tge2e-local ready on 127.0.0.1:$PORT"; exit 0; }
    sleep 0.2
done
echo "tge2e-local did not answer on 127.0.0.1:$PORT:" >&2
cat "$DIR/sshd.log" >&2
if [[ -f $PIDFILE ]]; then kill "$(cat "$PIDFILE")" 2>/dev/null || true; fi
cleanup_dir
exit 1
