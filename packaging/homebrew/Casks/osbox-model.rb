cask "osbox-model" do
  version "0.3.0"
  sha256 "08535b553a64f3270ba10f736858fee169fe996794ab102f55775266e894cc7d"

  url "https://github.com/OWNER/osbox/releases/download/v#{version}/OSBox-model.zip"
  name "OSBox language model"
  desc "Offline language model that helps OSBox understand more wordings"
  homepage "https://github.com/OWNER/osbox"

  artifact "OSBox-model/router.gguf", target: "~/Library/Application Support/osbox/router.gguf"
end
