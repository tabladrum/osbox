cask "osbox" do
  version "0.3.0"
  sha256 "3776171c8d443356fc9c311f8f5ec820e411d1e4070dafc719d971539632cc4d"

  url "https://github.com/OWNER/osbox/releases/download/v#{version}/OSBox-lite.zip"
  name "OSBox"
  desc "Offline Mac helper: say what you want, or paste an error or command"
  homepage "https://github.com/OWNER/osbox"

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
