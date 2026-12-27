# Third-party components

The [Apache-2.0 license](LICENSE) covers original zRemoteClient code. Third-party components retain their own copyright notices and licenses.

## Source included in this repository

The [workspace manifest](Cargo.toml) selects four local patches. Each upstream crate offers a choice of MIT or Apache-2.0. Original license files are included alongside the source.

| Component | Local changes | Upstream licenses |
| --- | --- | --- |
| [arboard 3.7.0](https://crates.io/crates/arboard/3.7.0) | [Linux file clipboard formats and macOS bindings](app/vendor/arboard/ZREMOTE.md) | [MIT](app/vendor/arboard/LICENSE-MIT.txt) or [Apache-2.0](app/vendor/arboard/LICENSE-APACHE.txt) |
| [ironrdp-client 0.3.0](https://crates.io/crates/ironrdp-client/0.3.0) | [Keep the transport open when a live resize fails](app/vendor/ironrdp-client/ZREMOTE.md) | [MIT](app/vendor/ironrdp-client/LICENSE-MIT) or [Apache-2.0](app/vendor/ironrdp-client/LICENSE-APACHE) |
| [ironrdp-rdpsnd-native 0.10.0](https://crates.io/crates/ironrdp-rdpsnd-native/0.10.0) | [Session audio routing, volume and test output](app/vendor/ironrdp-rdpsnd-native/README.md) | [MIT](app/vendor/ironrdp-rdpsnd-native/LICENSE-MIT) or [Apache-2.0](app/vendor/ironrdp-rdpsnd-native/LICENSE-APACHE) |
| [ironrdp-tls 0.3.2](https://crates.io/crates/ironrdp-tls/0.3.2) | [Peer certificate checks](app/vendor/ironrdp-tls/src/rustls_verifier.rs) and [traffic accounting](app/vendor/ironrdp-tls/src/flow.rs) | [MIT](app/vendor/ironrdp-tls/LICENSE-MIT) or [Apache-2.0](app/vendor/ironrdp-tls/LICENSE-APACHE) |

## Build and distribution

- [Cargo.lock](Cargo.lock) records the Rust dependencies, including Iced, wgpu and IronRDP. Run `cargo tree --locked -p zremoteclient` for the dependency graph on the current target.
- The native build fetches [FreeRDP and WinPR](https://github.com/FreeRDP/FreeRDP/tree/61927fa6a2a2176434cf9135bb70a0081da05e48) at the [locked revision](lab/freerdp.lock). Review the [upstream license](https://github.com/FreeRDP/FreeRDP/blob/61927fa6a2a2176434cf9135bb70a0081da05e48/LICENSE) and applicable component notices when packaging them.
- The [Windows packaging script](scripts/desktop.ps1) also copies OpenSSL, zlib, GCC and threading runtimes and the Visual C++ runtime. The [Unix build](scripts/native.sh) selects platform libraries and optional components such as CUPS and OpenH264.

This is a source inventory. Before redistributing a binary, review the exact libraries, enabled features and runtime files in that package and include their required notices.
