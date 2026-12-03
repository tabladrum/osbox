#!/bin/sh
# Build once; package the app and CLI with identical required runtime files.
set -eu
cd "$(dirname "$0")/.."
output="${1:-builds/macos-arm64}"
runtime="${2:-target/macos-runtime}"
sh tools/build-runtime-macos.sh "$runtime"
sh tools/build-macos.sh "$output/OSBox-native.app" "$runtime"
sh tools/package-macos.sh "$output/OSBox-native.app" "$output/OSBox-native.zip"
sh tools/package-cli-macos.sh "$runtime" "$output/OSBox-cli.zip"
