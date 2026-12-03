#!/bin/sh
# Makes the three downloads from a built app:
#   OSBox-native.zip  the app with intent and optional legacy router models
#   OSBox-lite.zip    the app with the intent model; legacy router omitted
#   OSBox-model.zip   the legacy router on its own, added later from the menu-bar icon
#                     (Add language model…) or with `brew install --cask osbox-model`
set -eu
cd "$(dirname "$0")/.."
app_bundle="${1:-builds/macos-arm64/OSBox-native.app}"
archive="${2:-builds/macos-arm64/OSBox-native.zip}"
out_dir="$(dirname "$archive")"
codesign --verify --deep --strict "$app_bundle"
ditto -c -k --keepParent --norsrc --noextattr "$app_bundle" "$archive"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
# Light app: keep intent.bin, omit the optional legacy router, then re-sign.
ditto "$app_bundle" "$work/OSBox-native.app"
rm -f "$work/OSBox-native.app/Contents/Resources/router.gguf"
codesign --force --sign - "$work/OSBox-native.app"
codesign --verify --deep --strict "$work/OSBox-native.app"
ditto -c -k --keepParent --norsrc --noextattr "$work/OSBox-native.app" "$out_dir/OSBox-lite.zip"
# Model add-on.
mkdir "$work/OSBox-model"
cp "$app_bundle/Contents/Resources/router.gguf" "$app_bundle/Contents/Resources/router-provenance.json" "$work/OSBox-model/"
cat > "$work/OSBox-model/README.txt" <<'TXT'
OSBox language model (offline, runs on your Mac).

To add it: click the OSBox icon in the menu bar, choose "Add language model…",
and pick this zip file (or router.gguf). OSBox checks its fingerprint first.
With Homebrew: brew install --cask osbox-model
TXT
ditto -c -k --keepParent --norsrc --noextattr "$work/OSBox-model" "$out_dir/OSBox-model.zip"

python3 - "$archive" "$out_dir/OSBox-lite.zip" "$out_dir/OSBox-model.zip" <<'PY'
import hashlib, pathlib, sys
for name in sys.argv[1:]:
    path = pathlib.Path(name)
    size = path.stat().st_size
    if size > 500_000_000:
        raise SystemExit(f"Download budget exceeded: {size} bytes > 500 MB")
    with path.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    path.with_suffix(".zip.sha256").write_text(f"{digest}  {path.name}\n")
    print(f"Download: {path} ({size:,} bytes, {size / 1_000_000:.1f} MB)")
    print(f"SHA256: {digest}")
PY
