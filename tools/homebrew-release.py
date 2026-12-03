"""Generate separate CLI/app Homebrew definitions for a public or private release."""
import hashlib
import json
import os
from pathlib import Path
import sys

archives, output = map(Path, sys.argv[1:3])
repository = 'tabladrum/osbox'
tag = os.environ.get('OSBOX_RELEASE_TAG', 'v0.3.0-beta.1')
version = tag.removeprefix('v')
homepage = f'https://github.com/{repository}'
metadata = os.environ.get('OSBOX_RELEASE_ASSETS')
assets = json.loads(Path(metadata).read_text()) if metadata else None
if assets:
    assert assets['tag_name'] == tag, 'Release tag and asset metadata disagree'
by_name = {row['name']: row for row in assets['assets']} if assets else {}


def download(name, cask=False):
    archive = archives/name
    with archive.open('rb') as stream:
        digest = hashlib.file_digest(stream, 'sha256').hexdigest()
    assert digest == archive.with_suffix('.zip.sha256').read_text().split()[0]
    if assets:
        asset = by_name[name]
        assert asset['state'] == 'uploaded' and asset['size'] == archive.stat().st_size
        if asset.get('digest'):
            assert asset['digest'] == 'sha256:'+digest
        url = f'https://api.github.com/repos/{repository}/releases/assets/{asset["id"]}'
        option = 'header' if cask else 'headers'
        headers = '["Accept: application/octet-stream", ("Authorization: Bearer #{ENV[\'HOMEBREW_GITHUB_API_TOKEN\']}" if ENV[\'HOMEBREW_GITHUB_API_TOKEN\'])].compact'
        stanza = f'  url "{url}",\n      {option}: {headers}'
    else:
        stanza = f'  url "{homepage}/releases/download/{tag}/{name}"'
    return f'  version "{version}"\n  sha256 "{digest}"\n\n{stanza}'


(output/'Formula').mkdir(parents=True, exist_ok=True)
(output/'Casks').mkdir(parents=True, exist_ok=True)
(output/'Formula/osbox-cli.rb').write_text('''class OsboxCli < Formula
  desc "Offline Mac assistant with an independent command-line runtime"
  homepage "'''+homepage+'"\n'+download('OSBox-cli.zip')+'''
  license "Apache-2.0"
  depends_on macos: :sonoma
  depends_on arch: :arm64

  def install
    libexec.install "runtime"
    bin.install_symlink libexec/"runtime/MacOS/osbox" => "o"
    doc.install "README.md"
  end

  def caveats
    <<~EOS
      OSBox is a private beta, signed ad hoc and not notarized.
      Some catalog actions run immediately; review requests and results.
      macOS permissions must be granted when needed.
      The app is installed separately: brew install --cask tabladrum/osbox/osbox
    EOS
  end

  test do
    assert_match '"family":"OpenApp"', pipe_output("#{bin}/o --intent-lines", "open safari\\n", 0)
  end
end
''')
(output/'Casks/osbox.rb').write_text('''cask "osbox" do
'''+download('OSBox-lite.zip', cask=True)+'''
  name "OSBox"
  desc "Offline Mac assistant with a native command bar"
  homepage "'''+homepage+'''"
  depends_on macos: ">= :sonoma"
  depends_on arch: :arm64
  app "OSBox-native.app", target: "OSBox.app"

  caveats <<~EOS
    Private beta: signed ad hoc, not notarized. macOS may block first launch.
    Press Option-Space to open the command bar.
    The CLI is separate: brew install tabladrum/osbox/osbox-cli
    Removing the app preserves shared journals, undo records and optional models.
  EOS
end
''')
(output/'Casks/osbox-model.rb').write_text('''cask "osbox-model" do
'''+download('OSBox-model.zip', cask=True)+'''
  name "OSBox optional legacy router"
  desc "Optional offline legacy routing model for OSBox"
  homepage "'''+homepage+'''"
  depends_on macos: ">= :sonoma"
  depends_on arch: :arm64
  artifact "OSBox-model/router.gguf", target: "~/Library/Application Support/osbox/router.gguf"
end
''')
print(f'Generated CLI formula and app/model casks for {tag}; authenticated asset URLs: {bool(assets)}')
