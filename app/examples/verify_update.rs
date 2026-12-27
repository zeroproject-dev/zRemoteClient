//! Offline validation for release tooling. No network or private key required.
#[path = "../src/updates/signing.rs"]
mod signing;

use anyhow::{Context, Result, ensure};
use std::{fs, path::PathBuf};

fn main() -> Result<()> {
    // Cargo target directories can be shared across checkouts. Refuse a stale
    // verifier instead of accepting a signature under a different identity.
    let checkout_key = fs::read_to_string("app/assets/updates.pub")?;
    ensure!(
        checkout_key.trim() == signing::PUBLIC_KEY.trim(),
        "Cached verifier key differs from this checkout. Rebuild in a separate target directory."
    );
    let mut results = serde_json::Map::new();
    for input in std::env::args_os().skip(1) {
        let path = PathBuf::from(input);
        let file = path
            .file_name()
            .and_then(|s| s.to_str())
            .context("filename")?;
        ensure!(
            file.starts_with(concat!(
                env!("ZRC_PRODUCT"),
                "-",
                env!("CARGO_PKG_VERSION"),
                "-"
            )),
            "Unexpected product or package version"
        );
        let sidecar = path.with_file_name(format!("{file}.sig"));
        ensure!(!path.is_symlink() && path.is_file());
        ensure!(!sidecar.is_symlink() && sidecar.is_file() && sidecar.metadata()?.len() <= 8192);
        let encoded = fs::read_to_string(sidecar)?;
        let (size, digest) = signing::verify(
            fs::File::open(&path)?,
            signing::PUBLIC_KEY,
            &encoded,
            file,
            env!("CARGO_PKG_VERSION"),
        )
        .with_context(|| format!("Invalid update signature for {file}"))?;
        results.insert(
            file.to_owned(),
            serde_json::json!({
                "signature": encoded.trim(), "size_bytes": size, "digest": digest
            }),
        );
    }
    ensure!(!results.is_empty(), "Expected at least one package");
    println!("{}", serde_json::Value::Object(results));
    Ok(())
}
