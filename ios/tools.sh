#!/bin/bash
# Installs what the build needs on a fresh Mac, for the Rust target named.
set -euo pipefail
version=2.49.1
sum=85a9fc411a8d0c1679093b9cd56f6cc4d6b360758eb8a0819cc730e10730f63b
cd "$RUNNER_TEMP"
curl -fsSL --retry 3 --max-time 120 -o xcodegen.zip \
  "https://github.com/yonaskolb/XcodeGen/releases/download/$version/xcodegen.zip"
echo "$sum  xcodegen.zip" | shasum -a 256 -c -
unzip -q xcodegen.zip -d xcodegen
bin=$(dirname "$(find "$PWD/xcodegen" -type f -name xcodegen -path '*/bin/*' | head -1)")
chmod +x "$bin/xcodegen"
echo "$bin" >> "$GITHUB_PATH"
command -v cmake || HOMEBREW_NO_AUTO_UPDATE=1 brew install cmake
cd "$GITHUB_WORKSPACE"
rustup target add "$1"
xcodebuild -version
