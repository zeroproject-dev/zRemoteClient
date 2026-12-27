# Changelog

## 0.2.0 — 2026-12-27

- Check for signed updates in **Settings → Updates**. Compatible installations check Dizt first. If Dizt is unavailable, stable builds can fall back to GitHub Releases when a signed release is available there.
- Download in the background and apply a verified update when the user exits. Switching tabs, closing a single session or moving a window does not start installation.
- Verify the package, its name and version before installation. A signature failure stops the update.
- Use the same Zero update key for Windows portable ZIPs, Linux AppImages and macOS app bundles. On macOS, verify the bundle identifier, version and code signature. Offer a manual download after a failed installation.

**Upgrading from 0.1.0** requires a one-time manual download. A Cargo development build does not replace itself.

## 0.1.0 — Stable

The [Windows x64 portable release on Dizt](https://dizt.zro.li/p/zero/zremoteclient) includes both RDP engines.

- Open multiple sessions, detach tabs and save resizable workspaces.
- Import and export profiles, connect from the command line and use the operating system credential store.
- Configure keyboard capture, resolution, clipboard sharing, audio and performance limits per session or profile.
- Switch between English and Spanish and between light and dark themes.

### Verify the Windows archive

Run this in the download directory before extracting the ZIP.

```powershell
Get-FileHash .\zRemoteClient-0.1.0-windows-x64.zip -Algorithm SHA256
```

Expected SHA-256 for this file only.

```text
9b41f0d42c3e073fc7dcee3b5846a4ee91b9e30f2e933adf37eb3b10e6a5356f
```
