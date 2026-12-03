cask "osbox-model" do
  version "0.3.0-beta.1"
  sha256 "b730bb08231cead87d9ae73fe1ab86579273534848579740bebfa2d9f9db95f5"

  url "https://api.github.com/repos/tabladrum/osbox/releases/assets/829446206",
      header: ["Accept: application/octet-stream", ("Authorization: Bearer #{ENV['HOMEBREW_GITHUB_API_TOKEN']}" if ENV['HOMEBREW_GITHUB_API_TOKEN'])].compact
  name "OSBox optional legacy router"
  desc "Optional offline legacy routing model for OSBox"
  homepage "https://github.com/tabladrum/osbox"
  depends_on macos: ">= :sonoma"
  depends_on arch: :arm64
  artifact "OSBox-model/router.gguf", target: "~/Library/Application Support/osbox/router.gguf"
end
