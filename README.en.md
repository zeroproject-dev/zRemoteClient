<p align="center">
  <img src="app/assets/zRemoteClient-Mosaico.svg" width="72" height="72" alt="">
</p>
<h1 align="center">zRemoteClient</h1>
<p align="center">
  A desktop RDP client with detachable tabs and saved grid layouts.
</p>
<p align="center">
  <a href="https://dizt.zro.li/p/zero/zremoteclient"><strong>Download for Windows x64</strong></a> ·
  <a href="#build-from-source">Build</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="README.md">Español</a>
</p>

![Test workspace with a large primary desktop and three RDP sessions stacked on the right](docs/prototipo/espacio-trabajo.png)

## Get started

[Download the stable 0.1.0 release from Dizt](https://dizt.zro.li/p/zero/zremoteclient), extract the entire ZIP and open `zRemoteClient.exe`. Keep the DLLs next to the executable. The [changelog](CHANGELOG.md) includes the SHA-256 checksum.

1. Select **New connection** and enter the host and username, or drag an `.rdp` file onto the window. Check the certificate fingerprint with the host administrator before saving an exception.
2. Click **+** to open another profile. In **Grid**, drag a divider to resize the desktops or drop one panel header onto another to swap them.
3. Select **Save workspace**. Next time, click its name in the sidebar to reopen the connections with the same layout and focus.

To move a session to another monitor, drag its tab out of the window. Select **Reattach** to bring it back without reconnecting.

## Session controls

| Task | How it works |
| --- | --- |
| Switch desktops | Click inside the desktop. Clipboard access follows focus, as does audio by default. |
| Share content | Choose the transfer direction for text, images and files in each profile. Clipboard sharing is bidirectional by default. |
| Resize a desktop | In [Display and resolution](docs/prototipo/resolucion-sesion.png), lock the current size or request a new one. Use local scaling if the server cannot resize live. |
| Manage bandwidth | Set separate foreground and background frame rates and a download limit per connection. Check live metrics under **Session controls → Diagnostics**. |
| Find a command | Press **Ctrl + Shift + P**. **F11** toggles full screen and **Ctrl + Alt + Shift + F12** toggles keyboard capture. |

Connect directly, through an OpenSSH tunnel or via RD Gateway with FreeRDP. The interface is available in English and Spanish, with [light](docs/prototipo/equipos-claro-en.png) and dark themes.

## Command line

From the client directory on Windows, use one of the following commands.

```powershell
.\zRemoteClient.exe --profile "Office" --fullscreen
.\zRemoteClient.exe /v:pc.example.org:3389 /u:alex
.\zRemoteClient.exe ".\office.rdp"
```

On Linux and macOS, `zremoteclient` accepts the same arguments. A new destination or an `.rdp` file opens the connection form. The client can retrieve a saved password from the system credential store. The CLI rejects password arguments.

## Build from source

The current source is **0.2.0 in development**. It adds signed updates for supported packages. Upgrading from 0.1.0 requires a manual download.

Install [stable Rust](https://rustup.rs/) and the [platform dependencies](CONTRIBUTING.md#build-requirements). To try IronRDP, run this command from the repository root in a graphical session.

```sh
cargo run --locked --profile lab -p zremoteclient
```

To add FreeRDP, use the script for your platform. It builds the adapter against the [pinned revision](lab/freerdp.lock).

| Platform | Command | Status |
| --- | --- | --- |
| Windows x64 | `./scripts/desktop.ps1 -Run` in PowerShell 7 | Portable build in `dist/windows-x64` |
| Linux | `bash scripts/desktop.sh` | Local build for X11 or Wayland |
| macOS | `bash scripts/desktop.sh` | Experimental. Session testing on a Mac is pending |

## Project

The [desktop app](app/src/) uses Rust, Iced and wgpu. It integrates [IronRDP](https://github.com/Devolutions/IronRDP) in Rust and loads [FreeRDP](https://github.com/FreeRDP/FreeRDP) through a [native adapter](lab/rdp/adapter.c).

[Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Apache-2.0 license](LICENSE) · [Third-party components](THIRD_PARTY.md)
