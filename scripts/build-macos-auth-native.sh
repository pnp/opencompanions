#!/bin/bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
output="$root/target/macos-auth-native"
features=""
if [[ $# -eq 1 && "$1" == "--files" ]]; then
    output="$root/target/macos-files-native"
    features="files-app"
elif [[ $# -eq 1 && "$1" == "--calendar" ]]; then
    output="$root/target/macos-calendar-native"
    features="calendar-app"
elif [[ $# -ne 0 ]]; then
    echo "Usage: $0 [--files|--calendar]" >&2
    exit 2
fi
python="$root/target/macos-auth-probe/python/bin/python"
if [[ "$(uname -s)" != Darwin || "$(uname -m)" != arm64 ]]; then
    echo "This diagnostic currently requires Apple Silicon macOS." >&2
    exit 1
fi
if [[ ! -x "$python" ]]; then
    echo "Prepare the pinned native SDK with the Python probe's requirements-broker.txt first." >&2
    exit 1
fi
mkdir -p "$output/sdk"
"$python" - "$output/sdk" <<'PY'
import hashlib
import importlib.metadata
import importlib.util
import pathlib
import shutil
import sys
import os
import tempfile

if importlib.metadata.version("pymsalruntime") != "0.20.7":
    raise SystemExit("Native SDK version mismatch.")
package = pathlib.Path(importlib.util.find_spec("pymsalruntime").origin).parent
library = package / "libmsalruntime_arm64.dylib"
expected = "ff52af3927bc1eb8db36c3f380a42afbd4ca419679928715f467d58e0a1d2c63"
if hashlib.sha256(library.read_bytes()).hexdigest() != expected:
    raise SystemExit("Native SDK checksum mismatch.")
output = pathlib.Path(sys.argv[1])
destination = output / "libmsalruntime.dylib"
if not destination.exists() or hashlib.sha256(destination.read_bytes()).hexdigest() != expected:
    with tempfile.NamedTemporaryFile(dir=output, prefix="msalruntime-", delete=False) as staging:
        temporary = pathlib.Path(staging.name)
    try:
        shutil.copyfile(library, temporary)
        os.replace(temporary, destination)
    finally:
        temporary.unlink(missing_ok=True)
licenses = importlib.metadata.distribution("pymsalruntime").files
for entry in licenses:
    if "/licenses/" in str(entry):
        source = pathlib.Path(importlib.metadata.distribution("pymsalruntime").locate_file(entry))
        if source.is_file():
            relative = str(entry).split("/licenses/", 1)[1]
            destination = output / "licenses" / relative
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, destination)
PY

export OPENCOMPANION_MSAL_RUNTIME="$output/sdk"
cargo build --manifest-path "$root/tools/macos-auth-native/Cargo.toml" \
    --locked --target aarch64-apple-darwin --target-dir "$output/build" --release \
    --features "$features"
binary="$output/build/aarch64-apple-darwin/release/companion-auth-macos"
# Keep each ad-hoc-signed executable immutable; rebuilt code must not reuse a stale local caller path.
digest="$(shasum -a 256 "$binary" | cut -c 1-12)"
name="mac-auth-$digest"
if [[ -f "$output/$name" ]]; then
    cmp -s "$binary" "$output/$name" || { echo "Artifact digest collision." >&2; exit 1; }
else
    cp "$binary" "$output/$name.new"
    mv -f "$output/$name.new" "$output/$name"
fi
if ! cmp -s "$output/sdk/libmsalruntime.dylib" "$output/libmsalruntime.dylib"; then
    cp "$output/sdk/libmsalruntime.dylib" "$output/libmsalruntime.dylib.new"
    mv -f "$output/libmsalruntime.dylib.new" "$output/libmsalruntime.dylib"
fi
ditto "$output/sdk/licenses" "$output/licenses"
codesign --verify --strict "$output/$name"
printf '%s\n' "$name" > "$output/latest-probe.new"
mv -f "$output/latest-probe.new" "$output/latest-probe"
python3 - "$output" "$name" <<'PY'
import pathlib
import sys

output = pathlib.Path(sys.argv[1])
names = (sys.argv[2], "libmsalruntime.dylib")
for name in names:
    print(f"{name}: {(output / name).stat().st_size} bytes")
print("Runtime dependencies: macOS, Company Portal, the adjacent Microsoft native SDK. No Python, Azure CLI or .NET.")
print("Local diagnostic only: review the native SDK terms in licenses/ before any redistribution.")
print(f"Run: {output / sys.argv[2]}")
PY
