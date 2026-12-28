# Horizon Launcher

Native Linux desktop launcher for the Rust-based Horizon Minecraft client.

## Repository & Official Endpoints

- Horizon GitHub: `https://github.com/horizon-rust/horizon`
- Releases API: `https://api.github.com/repos/horizon-rust/horizon/releases?per_page=15`
- Launch API Guide: `https://github.com/horizon-rust/horizon/blob/main/docs/api/launch-guide.md`
- Mojang Manifest v2: `https://piston-meta.mojang.com/mc/game/version_manifest_v2.json`
- Mojang Assets CDN: `https://resources.download.minecraft.net/`

## System Dependencies

- Arch Linux: `sudo pacman -Syu --needed alsa-lib systemd-libs vulkan-icd-loader jdk25-openjdk`
- Ubuntu / Debian: `sudo apt install libasound2t64 libudev1 libvulkan1 openjdk-25-jdk`
- Fedora: `sudo dnf install alsa-lib systemd-libs vulkan-loader java-25-openjdk`

## Build & Test

All launcher artwork (`ui/assets/*.jpg`) is compiled directly into the native binary via Slint `@image-url`.

```bash
cargo test
./packaging/build-appimage.sh
```
