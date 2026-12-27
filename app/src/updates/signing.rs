//! The packager and the installed client use the same public key and checks.
use anyhow::{Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use minisign_verify::{PublicKey, Signature};
use sha2::{Digest, Sha256};
use std::io::Read;

pub const PUBLIC_KEY: &str = include_str!("../../assets/updates.pub");
pub const MAX_PACKAGE: u64 = 256 * 1024 * 1024;

fn decoded(s: &str) -> Result<String> {
    ensure!(s.len() <= 8192);
    Ok(String::from_utf8(STANDARD.decode(s.trim())?)?)
}
pub fn signature(encoded: &str, file: &str, version: &str) -> Result<Signature> {
    let sig = Signature::decode(&decoded(encoded)?)?;
    let mut fields = sig.trusted_comment().split('\t');
    let mut found_file = false;
    let mut found_version = false;
    for field in &mut fields {
        if let Some(v) = field.strip_prefix("version:") {
            ensure!(!found_version && v == version);
            found_version = true;
        }
        if let Some(f) = field.strip_prefix("file:") {
            ensure!(!found_file && f == file);
            found_file = true;
        }
    }
    ensure!(found_file && found_version);
    Ok(sig)
}

pub fn verify(
    mut reader: impl Read,
    key: &str,
    encoded: &str,
    file: &str,
    version: &str,
) -> Result<(u64, String)> {
    let sig = signature(encoded, file, version)?;
    let pk = PublicKey::decode(&decoded(key)?)?;
    let mut verifier = pk.verify_stream(&sig)?;
    let mut hash = Sha256::new();
    let mut total = 0;
    let mut buf = [0; 32768];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_PACKAGE {
            bail!("size")
        }
        verifier.update(&buf[..n]);
        hash.update(&buf[..n]);
    }
    ensure!(total > 0);
    verifier.finalize()?;
    Ok((total, format!("sha256:{:x}", hash.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_signature_is_bound_to_its_platform_architecture_and_version() {
        let fixtures: serde_json::Value =
            serde_json::from_str(include_str!("fixtures.json")).unwrap();
        let key = fixtures["key"].as_str().unwrap();
        let bytes = b"fixture-v3".as_slice();
        PublicKey::decode(&decoded(PUBLIC_KEY).unwrap()).unwrap();
        for (os, ext) in [
            ("windows", "zip"),
            ("linux", "AppImage"),
            ("darwin", "app.tar.gz"),
        ] {
            for arch in ["x86_64", "aarch64"] {
                let target = format!("{os}-{arch}");
                let file = format!("zRemoteClient-0.3.0-{target}.{ext}");
                let sig = fixtures[&target].as_str().unwrap();
                verify(bytes, key, sig, &file, "0.3.0").unwrap();
                assert!(verify(bytes, PUBLIC_KEY, sig, &file, "0.3.0").is_err());
                assert!(verify(bytes, key, sig, "other.zip", "0.3.0").is_err());
                assert!(verify(bytes, key, sig, &file, "0.3.1").is_err());
                assert!(verify(b"edited".as_slice(), key, sig, &file, "0.3.0").is_err());
                assert!(verify(bytes, key, "", &file, "0.3.0").is_err());
            }
        }
    }
}
