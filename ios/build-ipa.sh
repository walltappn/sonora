#!/bin/bash
# Builds an unsigned Driftwave.ipa on a Mac, the same way the GitHub build does. Sideloadly signs it
# while installing. Run it from anywhere inside the repository, on the ios-app branch.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

for tool in xcodebuild rustup cargo xcodegen cmake; do
  command -v "$tool" > /dev/null || {
    echo "missing: $tool (see ios/BUILD-ON-A-MAC.md)" >&2
    exit 1
  }
done
xcodebuild -version

# arm64 Macs and Intel Macs both build for the phone's arm64
rustup target add aarch64-apple-ios
export IPHONEOS_DEPLOYMENT_TARGET=17.0
export LIBCLANG_PATH="$(xcode-select -p)/Toolchains/XcodeDefault.xctoolchain/usr/lib"
cargo build --release --locked -p mobile --target aarch64-apple-ios

cd ios
xcodegen
xcodebuild -project Driftwave.xcodeproj -scheme Driftwave -configuration Release \
  -sdk iphoneos -derivedDataPath build CODE_SIGNING_ALLOWED=NO build
rm -rf Payload Driftwave.ipa
mkdir Payload
cp -R build/Build/Products/Release-iphoneos/Driftwave.app Payload/
zip -qry Driftwave.ipa Payload
rm -rf Payload
echo "built: $PWD/Driftwave.ipa"
