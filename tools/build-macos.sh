#!/bin/sh
# App frontend + a copy of the common runtime; no CLI installation side effects.
set -eu
cd "$(dirname "$0")/.."
app_bundle="${1:-builds/macos-arm64/OSBox-native.app}"
runtime_dir="${2:-target/macos-runtime}"
if [ "$#" -lt 2 ]; then sh tools/build-runtime-macos.sh "$runtime_dir"; fi
python3 tools/runtime-manifest.py verify "$runtime_dir"
mkdir -p "$(dirname "$app_bundle")" target/swift-module-cache
work="$(mktemp -d "$(dirname "$app_bundle")/.osbox-app.XXXXXX")"
trap 'rm -rf "$work"' EXIT
staged="$work/OSBox-native.app"
mkdir -p "$staged/Contents"
ditto "$runtime_dir" "$staged/Contents"
swiftc -O -target arm64-apple-macos14.0 -framework AppKit -module-cache-path target/swift-module-cache \
    packaging/macos/main.swift -o "$staged/Contents/MacOS/OSBox-native"
cp packaging/Info.plist "$staged/Contents/Info.plist"
cp packaging/macos/OSBox.icns "$staged/Contents/Resources/OSBox.icns"
if [ "${OSBOX_INCLUDE_ROUTER:-1}" = 1 ]; then
    cp target/router-v1/export/router.gguf "$staged/Contents/Resources/router.gguf"
    cp target/router-v1/export/provenance.json "$staged/Contents/Resources/router-provenance.json"
fi
if [ "${OSBOX_INCLUDE_PLANNER:-0}" = 1 ]; then
    python3 - <<'CHECK_MODEL'
import hashlib, json
from pathlib import Path
model = Path('target/osbox-trained.gguf')
provenance = json.loads(Path('target/planner-trained-provenance.json').read_text())
assert hashlib.sha256(model.read_bytes()).hexdigest() == provenance['sha256']
CHECK_MODEL
    cp target/osbox-trained.gguf "$staged/Contents/Resources/planner.gguf"
    cp target/planner-trained-provenance.json "$staged/Contents/Resources/planner-provenance.json"
fi
codesign --force --sign - "$staged"
codesign --verify --deep --strict "$staged"
python3 tools/runtime-manifest.py verify "$staged/Contents"
if [ -e "$app_bundle" ]; then
    identity="$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$app_bundle/Contents/Info.plist")"
    if [ "$identity" != local.osbox.desktop ]; then
        printf 'Refusing to replace an unrelated app: %s\n' "$app_bundle" >&2
        exit 1
    fi
    rm -rf "$app_bundle"
fi
mv "$staged" "$app_bundle"
printf 'Built app frontend: %s\n' "$app_bundle"
