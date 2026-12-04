class OsboxCli < Formula
  desc "Offline Mac assistant with an independent command-line runtime"
  homepage "https://github.com/tabladrum/osbox"
  version "1.0.0-beta.1"
  sha256 "876397ee16cae2f2327166f275b83ad5eb4f1649f97954d274af6ddbf4905785"

  url "https://github.com/tabladrum/osbox/releases/download/v1.0.0-beta.1/OSBox-cli.zip"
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
      OSBox is an early beta, signed ad hoc and not notarized.
      Some catalog actions run immediately; review requests and results.
      macOS permissions must be granted when needed.
      The app is installed separately: brew install --cask tabladrum/osbox/osbox
    EOS
  end

  test do
    assert_match '"family":"OpenApp"', pipe_output("#{bin}/o --intent-lines", "open safari\n", 0)
  end
end
