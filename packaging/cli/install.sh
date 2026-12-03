#!/bin/sh
# Standalone macOS CLI installer. No Python, app bundle, sudo or shell edits.
set -eu
package_dir="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)"
prefix="${HOME:?HOME must be set}/.local"
case "$package_dir" in
    */libexec/osbox-cli/versions/*) prefix="${package_dir%/libexec/osbox-cli/versions/*}" ;;
esac
remove=0
while [ "$#" -gt 0 ]; do
    case "$1" in
        --prefix) [ "$#" -ge 2 ] || { printf 'Missing --prefix value\n' >&2; exit 2; }; prefix="$2"; shift 2 ;;
        --remove) remove=1; shift ;;
        --help|-h) printf 'Usage: sh install.sh [--prefix DIRECTORY] [--remove]\nDefault: ~/.local; installed copies remember their prefix.\n'; exit 0 ;;
        *) printf 'Unknown option: %s\n' "$1" >&2; exit 2 ;;
    esac
done
if [ "$(uname -s)/$(uname -m)" != Darwin/arm64 ]; then
    printf 'This CLI package requires an Apple Silicon Mac.\n' >&2; exit 1
fi
major="$(sw_vers -productVersion | cut -d. -f1)"
[ "$major" -ge 14 ] || { printf 'macOS 14 or later is required.\n' >&2; exit 1; }
if [ "$remove" = 1 ] && [ ! -d "$prefix" ]; then
    printf 'The CLI is not installed at %s.\n' "$prefix"; exit 0
fi
mkdir -p "$prefix"
prefix="$(CDPATH= cd -- "$prefix" && pwd -P)"
product="$prefix/libexec/osbox-cli"
link="$prefix/bin/o"
owned_target='../libexec/osbox-cli/current/runtime/MacOS/osbox'
marker='OSBox standalone CLI installation v1'
if [ -L "$product" ]; then
    printf 'Refusing to manage a symlinked product directory: %s\n' "$product" >&2; exit 1
fi
if [ -e "$product" ] && { [ ! -f "$product/.osbox-cli-owned" ] || [ "$(cat "$product/.osbox-cli-owned")" != "$marker" ]; }; then
    printf 'Refusing to replace an unmanaged directory: %s\n' "$product" >&2; exit 1
fi
if [ "$remove" = 1 ] && [ ! -d "$product" ]; then
    printf 'The CLI is not installed at %s.\n' "$prefix"; exit 0
fi
if [ "$remove" = 0 ]; then
    case "$prefix/" in "$package_dir/"*) printf 'Choose a prefix outside the extracted archive.\n' >&2; exit 1 ;; esac
    if [ -e "$link" ] || [ -L "$link" ]; then
        if [ ! -L "$link" ]; then
            printf 'An unrelated o exists; it was not replaced: %s\n' "$link" >&2; exit 1
        fi
        target="$(readlink "$link")"
        case "$target" in
            "$owned_target"|"$product/current/runtime/MacOS/osbox"|/Applications/OSBox.app/Contents/MacOS/osbox) ;;
            *) printf 'An unrelated o link exists; it was not replaced: %s\n' "$link" >&2; exit 1 ;;
        esac
    fi
    # Verify the complete extracted package before changing an installed version.
    (cd "$package_dir" && /usr/bin/shasum -a 256 -c SHA256SUMS >/dev/null)
    for binary in osbox osbox-train osbox-infer osbox-pim; do
        /usr/bin/codesign --verify --strict "$package_dir/runtime/MacOS/$binary"
    done
fi
mkdir -p "$product"
if [ ! -f "$product/.osbox-cli-owned" ]; then printf '%s\n' "$marker" > "$product/.osbox-cli-owned"; fi
if ! mkdir "$product/.install-lock" 2>/dev/null; then
    printf 'Another installation is active (or left a lock): %s/.install-lock\n' "$product" >&2; exit 1
fi
staging=''
cleanup() {
    [ -z "$staging" ] || rm -rf "$staging"
    rm -f "$product/.current.$$" "$prefix/bin/.osbox-o.$$"
    rmdir "$product/.install-lock" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' HUP TERM
if [ "$remove" = 1 ]; then
    if [ -L "$link" ]; then
        target="$(readlink "$link")"
        case "$target" in "$owned_target"|"$product/current/runtime/MacOS/osbox") rm "$link" ;; esac
    fi
    rm -rf "$product"
    printf 'Removed the CLI at %s. OSBox.app and shared user data were kept.\n' "$prefix"
    exit 0
fi
package_id="$(/usr/bin/shasum -a 256 "$package_dir/SHA256SUMS" | cut -d' ' -f1)"
destination="$product/versions/$package_id"
mkdir -p "$product/versions" "$prefix/bin"
if [ -e "$destination" ]; then
    [ "$(/usr/bin/shasum -a 256 "$destination/SHA256SUMS" | cut -d' ' -f1)" = "$package_id" ] || { printf 'Installed version manifest changed; refusing to reuse it.\n' >&2; exit 1; }
    (cd "$destination" && /usr/bin/shasum -a 256 -c SHA256SUMS >/dev/null)
else
    staging="$(mktemp -d "$product/.install.XXXXXX")"
    ditto "$package_dir" "$staging"
    [ "$(/usr/bin/shasum -a 256 "$staging/SHA256SUMS" | cut -d' ' -f1)" = "$package_id" ] || exit 1
    (cd "$staging" && /usr/bin/shasum -a 256 -c SHA256SUMS >/dev/null)
    mv "$staging" "$destination"
    staging=''
fi
ln -s "versions/$package_id" "$product/.current.$$"
# BSD mv -h replaces a directory symlink rather than moving inside it.
mv -fh "$product/.current.$$" "$product/current"
ln -s "$owned_target" "$prefix/bin/.osbox-o.$$"
mv -f "$prefix/bin/.osbox-o.$$" "$link"
printf 'Installed independent CLI: %s\nRuntime: %s\n' "$link" "$destination/runtime"
printf 'Try: %s --help\nRemove: %s install-command --remove\n' "$link" "$link"
case ":${PATH:-}:" in *":$prefix/bin:"*) ;; *) printf 'For a short o command, add %s/bin to PATH. No shell files were changed.\n' "$prefix" ;; esac
