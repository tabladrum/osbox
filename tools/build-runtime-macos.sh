#!/bin/sh
# One runtime build, consumed by both independently installed frontends.
set -eu
cd "$(dirname "$0")/.."
runtime_dir="${1:-target/macos-runtime}"
if [ "$(uname -s)/$(uname -m)" != Darwin/arm64 ]; then
    printf 'This packaging target requires an Apple Silicon Mac.\n' >&2
    exit 1
fi
if [ ! -f target/intent/intent.bin ]; then
    printf 'Missing target/intent/intent.bin; export the intent model before packaging.\n' >&2
    exit 1
fi
sh tools/prepare-planner.sh
MACOSX_DEPLOYMENT_TARGET=14.0 cargo build --release --locked --bins
mkdir -p "$(dirname "$runtime_dir")" target/swift-module-cache
work="$(mktemp -d "${runtime_dir}.build.XXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/MacOS" "$work/Resources"
cp target/release/osbox target/release/osbox-train "$work/MacOS/"
cp target/llama-build/bin/llama-completion "$work/MacOS/osbox-infer"
strip -x "$work/MacOS/osbox-infer"
# Embed usage descriptions so the same helper is usable outside an app bundle.
swiftc -O -target arm64-apple-macos14.0 -module-cache-path target/swift-module-cache \
    packaging/macos/pim.swift -o "$work/MacOS/osbox-pim" \
    -Xlinker -sectcreate -Xlinker __TEXT -Xlinker __info_plist \
    -Xlinker packaging/macos/runtime-helper.plist
cp target/intent/intent.bin "$work/Resources/intent.bin"
cp target/minilm-base/README.md "$work/Resources/MiniLM-README.md"
cp target/llama.cpp/LICENSE "$work/Resources/llama.cpp-LICENSE"
cp LICENSE "$work/Resources/Qwen-Apache-2.0-LICENSE"
cp LICENSE THIRD_PARTY.md "$work/Resources/"
for binary in osbox osbox-train osbox-infer osbox-pim; do
    codesign --force --sign - "$work/MacOS/$binary"
    codesign --verify --strict "$work/MacOS/$binary"
done
python3 tools/runtime-manifest.py create "$work"
if [ -e "$runtime_dir" ]; then
    if [ ! -f "$runtime_dir/Resources/runtime.json" ]; then
        printf 'Refusing to replace an unmanaged runtime directory: %s\n' "$runtime_dir" >&2
        exit 1
    fi
    rm -rf "$runtime_dir"
fi
mv "$work" "$runtime_dir"
trap - EXIT
printf 'Built shared runtime: %s\n' "$runtime_dir"
