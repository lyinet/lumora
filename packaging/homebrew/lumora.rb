# Draft only. Do not submit this file to a Homebrew tap until a signed,
# notarized release exists and the real DMG SHA-256 has replaced the marker.
# 仅为草案。签名并公证的版本准备好、并替换真实 DMG SHA-256 后再提交。
# 僅為草案。簽名並公證的版本準備好、並替換真實 DMG SHA-256 後再提交。
cask "lumora" do
  version "0.7.0"
  sha256 "REPLACE_WITH_RELEASE_DMG_SHA256"

  url "https://github.com/lyinet/lumora/releases/download/v#{version}/Lumora-#{version}.dmg"
  name "Lumora"
  desc "Native macOS screen capture and recording tool"
  homepage "https://github.com/lyinet/lumora"
  license "mit"

  app "Lumora.app"
end
