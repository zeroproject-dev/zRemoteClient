# Local changes to arboard 3.7.0

Source files, examples, the published manifest and licenses come from [arboard 3.7.0](https://crates.io/crates/arboard/3.7.0). The release archive was verified against the original Cargo.lock checksum `aeb9553e62312c8756a5979254fc6d7da8bbeb5986a1e17037fab932f7037917`.

- The X11 and Wayland data-control backends offer `x-special/gnome-copied-files` together with `text/uri-list`. Both formats refer to the same percent-encoded file URLs. Use the copy action with LF separators for the former and keep the original CRLF separators in the URI list. No change to advertised files or source file permissions.
- Use the current `image::ImageReader` path for the image version in the workspace.
- On macOS, use the current objc2 CoreGraphics constructors and byte-order flag. Drop redundant unsafe blocks around safe AppKit and Foundation calls. The underlying clipboard formats are unchanged.
- Remove the local patch when an upstream release supports these targets and passes a file copy round trip between Thunar and Windows Explorer over RDP.
