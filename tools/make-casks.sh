#!/bin/sh
# Writes the Homebrew casks for a release, with the real checksums.
#   OSBOX_RELEASES=https://github.com/<you>/osbox/releases/download sh tools/make-casks.sh
# Then commit packaging/homebrew/Casks/*.rb to a tap repository named
# homebrew-osbox, so people can run:  brew install --cask <you>/osbox/osbox
set -eu
cd "$(dirname "$0")/.."
dir="${1:-builds/macos-arm64}"
packaging_dir="${2:-packaging/homebrew}"
mkdir -p "$packaging_dir/Casks" "$packaging_dir/Formula"
releases="${OSBOX_RELEASES:-https://github.com/OWNER/osbox/releases/download}"
version="$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' packaging/Info.plist)"
lite_sha="$(cut -d' ' -f1 "$dir/OSBox-lite.zip.sha256")"
model_sha="$(cut -d' ' -f1 "$dir/OSBox-model.zip.sha256")"
cli_sha="$(cut -d' ' -f1 "$dir/OSBox-cli.zip.sha256")"
cat > "$packaging_dir/Casks/osbox.rb" <<RB
cask "osbox" do
  version "$version"
  sha256 "$lite_sha"

  url "$releases/v#{version}/OSBox-lite.zip"
  name "OSBox"
  desc "Offline Mac helper: say what you want, or paste an error or command"
  homepage "${OSBOX_HOMEPAGE:-https://github.com/OWNER/osbox}"

  depends_on macos: ">= :sonoma"
  depends_on arch: :arm64

  app "OSBox-native.app", target: "OSBox.app"
  caveats <<~EOS
    Press Option-Space to open OSBox from anywhere.
    The independent terminal command is installed with the osbox-cli formula.
    Uninstalling this app keeps shared journals, undo data and optional models.
    The intent model is included. To add the optional legacy routing fallback:
      brew install --cask osbox-model
  EOS
end
RB
cat > "$packaging_dir/Casks/osbox-model.rb" <<RB
cask "osbox-model" do
  version "$version"
  sha256 "$model_sha"

  url "$releases/v#{version}/OSBox-model.zip"
  name "OSBox language model"
  desc "Offline language model that helps OSBox understand more wordings"
  homepage "${OSBOX_HOMEPAGE:-https://github.com/OWNER/osbox}"

  artifact "OSBox-model/router.gguf", target: "~/Library/Application Support/osbox/router.gguf"
end
RB
cat > "$packaging_dir/Formula/osbox-cli.rb" <<RB
class OsboxCli < Formula
  desc "Offline Mac command-line assistant with its own shared-engine runtime"
  homepage "${OSBOX_HOMEPAGE:-https://github.com/OWNER/osbox}"
  url "$releases/v$version/OSBox-cli.zip"
  version "$version"
  sha256 "$cli_sha"
  license "Apache-2.0"

  depends_on macos: :sonoma
  depends_on arch: :arm64

  def install
    libexec.install "runtime"
    bin.install_symlink libexec/"runtime/MacOS/osbox" => "o"
    doc.install "README.md"
  end

  test do
    assert_match "open safari", pipe_output("#{bin}/o --intent-lines", "open safari\\n", 0)
    assert_match '"family":"OpenApp"', pipe_output("#{bin}/o --intent-lines", "open safari\\n", 0)
  end
end
RB
printf 'Wrote independent app/model casks and CLI formula (version %s)\n' "$version"
