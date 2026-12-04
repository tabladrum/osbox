cask "osbox-model" do
  version "1.0.0-beta.1"
  sha256 "f3abd66ac0efa0153731f3d8ba387ceb7af08714beea8018371daa207afc3a40"

  url "https://github.com/tabladrum/osbox/releases/download/v1.0.0-beta.1/OSBox-model.zip"
  name "OSBox optional legacy router"
  desc "Optional offline legacy routing model for OSBox"
  homepage "https://github.com/tabladrum/osbox"
  depends_on macos: ">= :sonoma"
  depends_on arch: :arm64
  artifact "OSBox-model/router.gguf", target: "~/Library/Application Support/osbox/router.gguf"
end
