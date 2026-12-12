<div align="center">

<img src="./ios/art/icon.png" alt="" width="96" height="96">

<h1>Driftwave</h1>

### Sonora, ported to the iPhone

A native SwiftUI iPhone app built on the Rust core of [Sonora](https://github.com/sonorahq/sonora),
the open-source desktop music client. Stream from your services, play your own files, and let
radios keep the music going.

</div>

> [!NOTE]
> Driftwave is not on the App Store. You install it yourself with **sideloading**, using a free
> Apple ID and a computer. The steps are below.

## Features

- **Streaming services:** YouTube Music (works as a guest, no account needed), plus Sonora's other
  services and your own Jellyfin, Plex or Subsonic server.
- **Search that gets it right:** artists, songs, albums and playlists, most relevant first, with
  recent searches. Tapping a song plays it with similar songs after it.
- **Radios that keep going:** start a radio from any song, artist or album.
- **A home page made for you:** recommendations, "Because You Listened to…", your top artists and
  your radios, built from what you play. New listeners get the service's own picks.
- **Library:** liked songs and recently played (kept on the phone for guests), pins, downloads,
  and music imported from the Files app.
- **Now Playing:** synced lyrics, queue, equalizer, scrobbling, and Lock Screen, Control Center
  and CarPlay Now Playing controls.

## Install on your iPhone

You need a Windows PC or a Mac, a USB cable, and an Apple ID. A free Apple ID works.

### 1. Get the app file

1. Open the [iOS build page](https://github.com/walltappn/driftwave/actions/workflows/ios.yml)
   and pick the newest run with a green check.
2. Under **Artifacts**, download **Driftwave-macos-…** (any of them, not "simulator"). GitHub asks
   you to sign in first; a free account is enough.
3. Unzip it into a new, empty folder. Inside is `Driftwave.ipa`.

Or build it yourself on a Mac: see [ios/BUILD-ON-A-MAC.md](./ios/BUILD-ON-A-MAC.md).

### 2. Set up Sideloadly

1. Install [Sideloadly](https://sideloadly.io/) and open it.
2. **Windows only:** also install iTunes and iCloud, the versions from Apple's website, not the
   Microsoft Store ones. [Sideloadly's page](https://sideloadly.io/) links to both.
3. Plug in your iPhone, unlock it, and tap **Trust** if it asks.

### 3. Install

1. Drag `Driftwave.ipa` into Sideloadly.
2. Type your Apple ID email and click **Start**. Sign in with your Apple ID password and
   two-factor code when Sideloadly asks. They go to Apple only.
3. Wait until Sideloadly says **Done**.

### 4. Allow it on the iPhone

1. **Settings → General → VPN & Device Management**, tap your Apple ID under Developer App, then
   **Trust**.
2. On iOS 16 or later, turn on **Settings → Privacy & Security → Developer Mode** and let the
   phone restart.
3. Open Driftwave.

### Keeping it working

- With a free Apple ID, the app stops opening after **7 days** until it's installed again.
- To have Sideloadly renew it on its own, turn on Wi-Fi syncing for the iPhone in iTunes (or
  Finder on a Mac) and leave Sideloadly's automatic refresh on. The computer has to be on, and
  on the same Wi-Fi as the phone, at least every few days.
- **Updating:** install a new `Driftwave.ipa` over the old one with the same Apple ID. Don't delete
  the app first, or your likes and history go with it. Updates don't use up any of a free Apple
  ID's 10 app IDs per week.

## How it's built

- [`crates/mobile`](./crates/mobile) is Sonora's Rust core wrapped as a small library the app talks
  to in JSON.
- [`ios`](./ios) is the SwiftUI app, generated with XcodeGen.
- [`.github/workflows/ios.yml`](./.github/workflows/ios.yml) builds an unsigned `Driftwave.ipa`
  on GitHub's Macs on every push to the `ios-app` branch.

## Not a piracy tool

Like Sonora, Driftwave does not export decrypted streams or turn protected streams into files,
and it doesn't get around subscriptions. If a service needs a subscription to play a song, so
does Driftwave.

## Credits and license

Driftwave is built on [Sonora](https://github.com/sonorahq/sonora) by its contributors. Both are
free software under the GNU General Public License v3 or later; see [COPYING](./COPYING).
Driftwave is an unofficial port and isn't made or supported by the Sonora team.
