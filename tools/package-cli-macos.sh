#!/bin/sh
# Package the standalone CLI directly from the common runtime (no .app needed).
set -eu
cd "$(dirname "$0")/.."
runtime_dir="${1:-target/macos-runtime}"
archive="${2:-builds/macos-arm64/OSBox-cli.zip}"
python3 tools/runtime-manifest.py verify "$runtime_dir"
mkdir -p "$(dirname "$archive")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
package="$work/OSBox-cli"
mkdir -p "$package/bin"
ditto "$runtime_dir" "$package/runtime"
ln -s ../runtime/MacOS/osbox "$package/bin/o"
cp packaging/cli/install.sh "$package/install.sh"
cp packaging/cli/README.md "$package/README.md"
chmod 755 "$package/install.sh"
python3 - "$package" <<'HASHES'
import hashlib, pathlib, sys
root = pathlib.Path(sys.argv[1])
rows = []
for path in sorted(root.rglob('*')):
    if path.is_file():
        with path.open('rb') as stream:
            rows.append(f'{hashlib.file_digest(stream, "sha256").hexdigest()}  {path.relative_to(root)}\n')
(root/'SHA256SUMS').write_text(''.join(rows))
HASHES
ditto -c -k --keepParent --norsrc --noextattr "$package" "$archive"
python3 - "$archive" <<'ARCHIVE'
import hashlib, pathlib, sys
path = pathlib.Path(sys.argv[1])
assert path.stat().st_size < 100_000_000, 'CLI archive exceeds 100 MB budget'
with path.open('rb') as stream:
    digest = hashlib.file_digest(stream, 'sha256').hexdigest()
path.with_suffix('.zip.sha256').write_text(f'{digest}  {path.name}\n')
print(f'CLI archive: {path} ({path.stat().st_size:,} bytes); SHA256 {digest}')
ARCHIVE
