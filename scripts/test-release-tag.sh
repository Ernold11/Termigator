#!/usr/bin/env bash
set -eu
cd "$(dirname "$0")/.."

check() {
    bash scripts/check-release-tag.sh "$1" <(printf '%s\n' \
        '[package]' 'version = "99.0.0"' \
        '[workspace.package]' 'version = "1.2.3-rc.2"')
}

check v1.2.3-rc.2
for tag in v1.2.3 v1.2.3-rc.1 v99.0.0; do
    if output=$(check "$tag" 2>&1); then
        echo "Accepted mismatched release tag $tag." >&2
        exit 1
    fi
    grep -F "Release tag $tag must be v1.2.3-rc.2." <<< "$output"
done
