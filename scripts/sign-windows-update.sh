#!/usr/bin/env bash
# Signs the Windows installer for Termigator's updater: <setup.exe>.minisig next to it, checked
# against the public key the app carries (packaging/windows/update-signing.pub). Without a
# signature made with that key the app never installs a download (termigator-core update_install).
#
#   scripts/sign-windows-update.sh target/windows/termigator-0.6.0-setup.exe
#
# The secret key: $TERMIGATOR_UPDATE_KEY, default ~/.minisign/termigator-update.key. Signed with the
# `minisign` tool when installed (it asks for the key's password, if it has one), else with
# scripts/minisign.py (Python 3 + cryptography; keys without a password only).
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
die() { printf 'sign-windows-update.sh: %s\n' "$*" >&2; exit 1; }

[[ $# -eq 1 ]] || die "usage: $0 <termigator-<version>-setup.exe>"
setup=$1
[[ -f $setup ]] || die "no such file: $setup"
name=$(basename "$setup")
[[ $name =~ ^termigator-[0-9]+(\.[0-9]+)*(-[0-9A-Za-z.]+)?-setup\.exe$ ]] || die "not an installer name: $name (termigator-<version>-setup.exe)"
key=${TERMIGATOR_UPDATE_KEY:-$HOME/.minisign/termigator-update.key}
pub="$REPO/packaging/windows/update-signing.pub"
[[ -f $key ]] || die "no secret key at $key (TERMIGATOR_UPDATE_KEY); see packaging/windows/UPDATES.md"

# The signed comment names the file: the app accepts it only as that release's installer.
trusted="timestamp:$(date +%s)	file:$name	hashed"
rm -f "$setup.minisig"
if command -v minisign >/dev/null; then
    minisign -S -s "$key" -m "$setup" -t "$trusted"
    minisign -V -p "$pub" -m "$setup"
else
    python3 "$REPO/scripts/minisign.py" sign -s "$key" -m "$setup" -t "$trusted"
    python3 "$REPO/scripts/minisign.py" verify -p "$pub" -m "$setup"
fi
echo "-> $setup.minisig"
