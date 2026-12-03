class OsboxCli < Formula
  desc "Offline Mac command-line assistant with its own shared-engine runtime"
  homepage "https://github.com/OWNER/osbox"
  url "https://github.com/OWNER/osbox/releases/download/v0.3.0/OSBox-cli.zip"
  version "0.3.0"
  sha256 "81718d911bb3f9ff1b5091de173a7e756780a25e5fd77052941d7e122375e0e3"
  license "Apache-2.0"

  depends_on macos: :sonoma
  depends_on arch: :arm64

  def install
    libexec.install "runtime"
    bin.install_symlink libexec/"runtime/MacOS/osbox" => "o"
    doc.install "README.md"
  end

  test do
    assert_match "open safari", pipe_output("#{bin}/o --intent-lines", "open safari\n", 0)
    assert_match '"family":"OpenApp"', pipe_output("#{bin}/o --intent-lines", "open safari\n", 0)
  end
end
