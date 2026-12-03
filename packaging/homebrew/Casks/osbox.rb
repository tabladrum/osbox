cask "osbox" do
  version "0.3.0-beta.1"
  sha256 "9fe6b48ceb35823d9656c8dc0eb8fcce623bcd512bf81e65ec973ddd136e138a"

  url "https://api.github.com/repos/tabladrum/osbox/releases/assets/829446205",
      header: ["Accept: application/octet-stream", ("Authorization: Bearer #{ENV['HOMEBREW_GITHUB_API_TOKEN']}" if ENV['HOMEBREW_GITHUB_API_TOKEN'])].compact
  name "OSBox"
  desc "Offline Mac assistant with a native command bar"
  homepage "https://github.com/tabladrum/osbox"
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
