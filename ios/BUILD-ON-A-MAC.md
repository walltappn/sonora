# Building the iPhone app on a Mac

This makes `Driftwave.ipa`, the file Sideloadly installs on an iPhone. It is unsigned on purpose:
Sideloadly signs it with the phone owner's Apple ID while installing, so no Apple ID or developer
account is needed on the Mac.

**For an AI assistant (such as Claude Code) doing this for someone:** follow the steps below in
order. Ask the Mac's owner before installing each tool. Don't sign anything, don't change Apple
ID settings, and don't push to any repository. The only thing to hand back is `ios/Driftwave.ipa`.

## What the Mac needs

- macOS 14 or newer.
- **Xcode** 16 or newer, from the App Store. Open it once, accept its licence and let it finish
  installing its parts. Then check: `xcodebuild -version`. If that complains about the command
  line tools, run `sudo xcode-select -s /Applications/Xcode.app`.
- **Homebrew**, from https://brew.sh, unless it's already there (`brew --version`).
- **Rust**, through rustup from https://rustup.rs. The repository pins the exact version, so
  rustup fetches it by itself on the first build.
- **XcodeGen** and **CMake**: `brew install xcodegen cmake`.
- **Git** (Xcode includes it).
- About 15 GB of free space, mostly for Xcode.

## Building

```sh
git clone --branch ios-app https://github.com/walltappn/sonora.git
cd sonora
bash ios/build-ipa.sh
```

The first build takes 15 to 30 minutes, mostly compiling the Rust core. Later builds are much
faster. When it's done it prints the path of `ios/Driftwave.ipa`.

To build a newer version later: `git pull`, then `bash ios/build-ipa.sh` again.

## Getting it to the phone's owner

Send them `ios/Driftwave.ipa` (AirDrop, a cloud drive, a message: it's about 20 to 40 MB). They
install it with Sideloadly over the copy they already have, with the same Apple ID, so their
settings and sign-ins are kept.

## If something goes wrong

- `missing: …`: install that tool as above.
- Errors in the `cargo build` step: run `rustup update`, then try again.
- Errors in the `xcodebuild` step: these are problems in the app's code. Send the last 50 lines or
  so of the output to the phone's owner, so they can be fixed.
