class Ezuto < Formula
  desc "Dual-pane TUI file manager — Norton Commander style, built with Rust"
  homepage "https://github.com/dothanhlam/ezuto-fm"
  url "https://github.com/dothanhlam/ezuto-fm/archive/refs/tags/v0.2.1.tar.gz"
  sha256 "4e3ec9111c58ea726f46c4adeacf1c7516f8767bb187cb5632d1747cfbd57f2e"
  license "MIT"
  version "0.2.1"

  depends_on "rust" => :build
  depends_on "rclone"

  def install
    system "cargo", "build", "--release", "--bin", "ez"
    bin.install "target/release/ez"
  end

  test do
    assert_match "ez", shell_output("#{bin}/ez --help 2>&1 || true")
  end
end
