# TunnelWarden v3

适用于 Windows x64 的 CPUI 原生 SSH 隧道管理器。

升级前请从托盘退出 TunnelWarden，沿用原安装包类型。原来用 NSIS 安装的用户请选择当前用户安装包 `-setup.exe`，用 Windows Installer 安装的用户请选择 `.msi`。为保留快捷方式和开机启动项，安装后的 CPUI 程序沿用文件名 `tunnelwarden-tauri.exe`。配置目录仍为 `%APPDATA%\dev.tunnelwarden.app`。

## 构建 Windows 安装包

安装 Rust MSVC 工具链、Windows SDK 和 Node.js 后，在本目录执行

```powershell
npm ci
./scripts/check.ps1
npm run bundle
```

版本号统一取自 Cargo.toml 的 `[workspace.package]`。Tauri CLI 只负责打包，客户端不依赖 WebView2。安装包和 SHA-256 校验文件位于 `../release-assets/v<版本号>/`。

[项目源码](https://github.com/wadaxiyang/TunnelWarden) · AGPL-3.0-or-later
