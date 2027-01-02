#!/bin/bash
# An RDP server for tests/live_rdp_tab.rs: FreeRDP's shadow server of a private, empty screen (never
# the desktop of the user) with network level authentication, on 127.0.0.1:33890. A Windows VM with
# user networking reaches it as 10.0.2.2:33890. Users: alice and bob. Needs freerdp and Xvfb; Ctrl+C ends it.
# No GFX pipeline: the client of Windows 11 24H2 and later ends the session over it (error 3334).
set -euo pipefail
dir=$(mktemp -d); display=:87
trap 'kill "${x:-}" 2>/dev/null || true; rm -rf "$dir"' EXIT
for user in alice bob; do winpr-hash3 -u "$user" -p "$user-test-pw" -f sam; done > "$dir/sam"
Xvfb "$display" -screen 0 1024x768x24 -nolisten tcp -noreset & x=$!
sleep 1
DISPLAY=$display HOME=$dir freerdp-shadow-cli3 /bind-address:127.0.0.1 /port:33890 /sam-file:"$dir/sam" /sec:nla +bitmap-compat -gfx
