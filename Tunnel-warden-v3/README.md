# TunnelWarden v3

Native CPUI desktop client for managing SSH tunnels on Windows x64.

For an upgrade, exit TunnelWarden from the tray and use the same installer type as before. Use the per-user `-setup.exe` for NSIS installations or the `.msi` for Windows Installer installations. The installed CPUI executable keeps the name `tunnelwarden-tauri.exe` for existing shortcuts and login entries. Settings remain in `%APPDATA%\dev.tunnelwarden.app`.

## Build Windows installers

From this folder, with Rust MSVC, Windows SDK and Node.js installed, run

```powershell
npm ci
./scripts/check.ps1
npm run bundle
```

The version comes from `[workspace.package]` in Cargo.toml. Tauri CLI packages the native binary without WebView2. Find the installers and SHA-256 hashes in `../release-assets/v<version>/`.

[Source code](https://github.com/wadaxiyang/TunnelWarden) · AGPL-3.0-or-later
