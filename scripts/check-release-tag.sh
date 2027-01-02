#!/usr/bin/env bash
set -eu

tag=$1
manifest=${2:-Cargo.toml}
version=$(awk '
    /^\[/ { workspace = ($0 ~ /^\[workspace\.package\][[:space:]]*$/) }
    workspace && /^[[:space:]]*version[[:space:]]*=[[:space:]]*"/ {
        split($0, parts, "\"")
        print parts[2]
        exit
    }
' "$manifest")
if [[ -z $version ]]; then
    echo "::error::Workspace version not found in $manifest." >&2
    exit 1
fi
if [[ $tag != "v$version" ]]; then
    echo "::error::Release tag $tag must be v$version." >&2
    exit 1
fi
