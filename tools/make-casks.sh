#!/bin/sh
# Generate the tap from checked archives. For private releases, pass GitHub's
# release JSON in OSBOX_RELEASE_ASSETS to use authenticated API asset URLs.
set -eu
cd "$(dirname "$0")/.."
python3 tools/homebrew-release.py "${1:-builds/macos-arm64}" "${2:-packaging/homebrew}"
