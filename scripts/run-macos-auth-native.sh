#!/bin/bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
output="$root/target/macos-auth-native"
if [[ ! -f "$output/latest-probe" ]]; then
    echo "Run scripts/build-macos-auth-native.sh first." >&2
    exit 1
fi
IFS= read -r name < "$output/latest-probe"
if [[ ! "$name" =~ ^mac-auth-[a-f0-9]{12}$ || ! -x "$output/$name" ]]; then
    echo "Invalid or missing local probe artifact." >&2
    exit 1
fi
exec "$output/$name" "$@"
