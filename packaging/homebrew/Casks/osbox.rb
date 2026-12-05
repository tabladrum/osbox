cask "osbox" do
  version "1.0.0-beta.2"
  sha256 "e6c7ee695c72b3a77f26b07745971c06a598fbe22a21f6ccaa7dc714ab294323"

  url "https://github.com/tabladrum/osbox/releases/download/v1.0.0-beta.2/OSBox-lite.zip"
  name "OSBox"
  desc "Offline Mac assistant with a native command bar"
  homepage "https://github.com/tabladrum/osbox"
  depends_on macos: ">= :sonoma"
  depends_on arch: :arm64
  app "OSBox-native.app", target: "OSBox.app"

  caveats <<~EOS
    Early beta: signed ad hoc, not notarized. macOS may block first launch.
    Press Option-Space to open the command bar.
    The CLI is separate: brew install tabladrum/osbox/osbox-cli
    Removing the app preserves shared journals, undo records and optional models.
  EOS
end
