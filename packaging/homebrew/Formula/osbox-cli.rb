class OsboxCli < Formula
  desc "Offline Mac assistant with an independent command-line runtime"
  homepage "https://github.com/tabladrum/osbox"
  version "0.3.0-beta.1"
  sha256 "1ec4ad786076946ae6931b9c574ee9c121244d0596e0a7889c63b4fc3f55ca94"

  url "https://github.com/tabladrum/osbox/releases/download/v0.3.0-beta.1/OSBox-cli.zip"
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
    assert_match '"family":"OpenApp"', pipe_output("#{bin}/o --intent-lines", "open safari\n", 0)
  end
end
