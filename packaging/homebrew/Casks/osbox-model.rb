cask "osbox-model" do
  version "1.0.0-beta.2"
  sha256 "eb7a9cf9d5898860712fcedcad6e54e8106631f4f2fbea1c0a47b71596200af6"

  url "https://github.com/tabladrum/osbox/releases/download/v1.0.0-beta.2/OSBox-model.zip"
  name "OSBox optional legacy router"
  desc "Optional offline legacy routing model for OSBox"
  homepage "https://github.com/tabladrum/osbox"
  depends_on macos: ">= :sonoma"
  depends_on arch: :arm64
  artifact "OSBox-model/router.gguf", target: "~/Library/Application Support/osbox/router.gguf"
end
