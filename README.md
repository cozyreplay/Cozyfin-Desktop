# Cozyfin Desktop

<img src="media/cozyfinmedia.png" alt="Cozyfin" width="480">

An unofficial [Jellyfin](https://jellyfin.org) desktop client built on [CEF](https://github.com/chromiumembedded/cef) and [mpv](https://mpv.io/).

Cozyfin Desktop is based on [Jellium Desktop](https://github.com/andrewrabert/jellium-desktop).

Cozyfin Desktop is intended for Jellyfin 12.4.

## Downloads
### Linux
- AppImage
  - [x86_64](https://nightly.link/cozyreplay/Cozyfin-Desktop/workflows/build-linux-appimage/main/linux-appimage-x86_64.zip)
  - [aarch64](https://nightly.link/cozyreplay/Cozyfin-Desktop/workflows/build-linux-appimage/main/linux-appimage-aarch64.zip)
- [Flatpak (non-Flathub bundle)](https://nightly.link/cozyreplay/Cozyfin-Desktop/workflows/build-linux-flatpak/main/linux-flatpak-x86_64.zip)

### macOS
- [Apple Silicon](https://nightly.link/cozyreplay/Cozyfin-Desktop/workflows/build-macos/main/macos-arm64.zip)

After installing, remove quarantine: 
```
sudo xattr -cr /Applications/Cozyfin\ Desktop.app
```

### Windows
- [x64](https://nightly.link/cozyreplay/Cozyfin-Desktop/workflows/build-windows/main/windows-x64.zip)
- [arm64](https://nightly.link/cozyreplay/Cozyfin-Desktop/workflows/build-windows/main/windows-arm64.zip)


## Updates

Cozyfin looks for a new version each time it starts, installs it, and uses it from the next start. Client Settings → Updates has a **Check for Updates** button and a switch to turn the automatic part off.

| Copy | How it updates |
| --- | --- |
| AppImage, Windows zip, macOS app | By itself. It needs write access to where it is installed. |
| Flatpak, or built from source | It tells you about a new version and opens the download page. |

## Estimates

Rough performance expectations for a modern desktop PC (8 or more CPU threads, SSD). **These are estimates, not benchmark results.** Actual numbers depend on your hardware, server, network and media.

### App speed

The app starting by itself, with no server connection and nothing playing.

| | Estimate |
| --- | --- |
| First start after a reboot | 1–3 seconds |
| Later starts (files already in memory) | 0.5–1.5 seconds |
| Memory once open | 300–600 MB |
| CPU once open and idle | Under 2% |

### Browsing and playback

| | Estimate |
| --- | --- |
| Launch to connect screen | 1–3 seconds |
| Memory while browsing | 400–800 MB |
| Memory during playback | 600 MB–1.5 GB |
| CPU while idle | Under 2% |
| CPU, 1080p H.264, software decoding | 2–10% |
| CPU, 4K HEVC 10-bit, software decoding | 15–50% |
| CPU, 4K HEVC 10-bit, hardware decoding | Under 10% |
| Browser disk cache | Up to 1 GiB (fixed limit) |

CPU figures are a share of the whole processor, and memory covers all of the app's processes.

Hardware decoding is off by default. If 4K video stutters or CPU use is high, turn it on in the settings or start the app with `--hwdec auto`.

## Development

This project uses [just](https://github.com/casey/just) as a command runner.

```
Available recipes:
    [package]
    appimage ...    # [linux] build AppImage
    flatpak ...     # [linux] build Flatpak bundle
    dmg             # [macos] build Apple Disk Image (.dmg)

    [maintenance]
    outdated      # List outdated dependencies
    clean         # Remove build artifacts

    [test]
    test          # Run tests

    [lint]
    fmt           # Format workspace
    fmt-check     # Check formatting
    clippy        # Run clippy
    lint          # Lint workspace
    strict-lint   # Strict lint workspace

    [build]
    build         # Build the app

    [run]
    run *args     # Run the app
```

### Releasing

1. Set `version` in `src/Cargo.toml` to a version without a suffix, such as `1.0.0`, build once so `src/Cargo.lock` follows, and commit both.
2. Tag that commit `v1.0.0` and push the tag. The `release` workflow builds every download and puts them in a **draft** release along with `latest.json`.
3. Sign it on the computer that has the signing key:
   ```
   gh release download v1.0.0 --pattern latest.json --dir dist --clobber
   cargo xtask sign
   gh release upload v1.0.0 dist/latest.json.sig
   ```
   Downloading `latest.json` from the draft's page and adding `latest.json.sig` to the draft there works as well. Sign only a release you started yourself.
4. Check the draft on GitHub and publish it as the latest release, not as a pre-release. Installed apps are offered it from then on. They refuse a release without the signature.

Installed apps read `https://github.com/cozyreplay/Cozyfin-Desktop/releases/latest/download/latest.json`. It is an ordinary download, so GitHub's API limit does not apply. To build a release by hand, put its downloads in `dist/` and run `cargo xtask manifest --dist dist`; add `--partial` when some systems are left out. Sign that file and upload `latest.json` and `latest.json.sig` along with them.

The private key is `~/.cozyfin-signing-key`, made once with `cargo xtask signing-key`. Keep a backup and never commit it or give it to GitHub. Installed apps trust only its other half, `src/cozyfin_rust/src/update/signing-key.pub`: if the private key is lost, they can no longer update themselves and users have to install the next version by hand. A fork needs its own key: delete that file and run the command.
