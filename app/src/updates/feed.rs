//! Only signed updater artifacts can reach the installer. Direct downloads
//! (including the original 0.1.0 ZIP) are never update candidates.
use super::{Channel, VERSION};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use minisign_verify::{PublicKey, Signature};
use reqwest::{Client, StatusCode, Url};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
    time::Duration,
};

const PUBLIC_KEY: &str = include_str!("../../assets/updates.pub");
#[cfg(test)]
#[path = "feed_tests.rs"]
pub(super) mod tests;
const REPO: &str = "zeroproject-dev/zRemoteClient";
const MAX_MANIFEST: u64 = 128 * 1024;
const MAX_PACKAGE: u64 = 256 * 1024 * 1024;
const ARCH: &str = std::env::consts::ARCH;
const OS: &str = std::env::consts::OS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Source {
    Dizt,
    GitHub,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Release {
    pub version: String,
    pub notes: String,
    pub source: Source,
    pub channel: Channel,
    url: String,
    signature: String,
    // Tauri's static manifest authenticates the payload by signature alone.
    digest: Option<String>,
    size: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Offline,
    Invalid,
    Disk,
    Signature,
    Server,
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
    #[serde(default)]
    notes: Option<String>,
    channel: Option<String>,
    artifact: Option<Artifact>,
    #[serde(flatten)]
    direct: std::collections::HashMap<String, serde_json::Value>,
}
#[derive(Deserialize)]
struct Artifact {
    filename: String,
    digest: String,
    size_bytes: u64,
    os: String,
    arch: String,
    format: String,
    kind: String,
    libc: String,
}
#[derive(Deserialize)]
struct Link {
    url: String,
    signature: String,
}

pub(super) fn format() -> (&'static str, &'static str) {
    match OS {
        "windows" => ("zip", "zip"),
        "macos" => ("tar.gz", "app.tar.gz"),
        _ => ("raw", "AppImage"),
    }
}
fn target() -> String {
    let os = if OS == "macos" { "darwin" } else { OS };
    format!("{os}-{ARCH}")
}
pub(super) fn filename(version: &str) -> String {
    format!("zRemoteClient-{version}-{}.{}", target(), format().1)
}

fn candidate(version: &str, channel: Channel) -> Result<bool> {
    ensure!(version.len() <= 64);
    let v = Version::parse(version)?;
    ensure!(v.build.is_empty() && (channel != Channel::Stable || v.pre.is_empty()));
    Ok(v > Version::parse(VERSION)?)
}
fn decoded(s: &str) -> Result<String> {
    ensure!(s.len() <= 8192);
    Ok(String::from_utf8(STANDARD.decode(s.trim())?)?)
}
fn signature(encoded: &str, version: &str) -> Result<Signature> {
    let sig = Signature::decode(&decoded(encoded)?)?;
    let mut fields = sig.trusted_comment().split('\t');
    let file = filename(version);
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
fn check_url(link: &str, source: Source, version: &str, digest: Option<&str>) -> Result<()> {
    let url = Url::parse(link)?;
    ensure!(
        url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    );
    let name = filename(version);
    match source {
        Source::Dizt => {
            let hash = digest.context("digest")?;
            ensure!(
                url.host_str() == Some("dizt.zro.li")
                    && url.path() == format!("/api/v1/blobs/{hash}/{name}")
            );
        }
        Source::GitHub => {
            ensure!(
                url.host_str() == Some("github.com")
                    && url.path() == format!("/{REPO}/releases/download/v{version}/{name}")
            );
        }
    }
    Ok(())
}

fn parse(data: &[u8], source: Source, channel: Channel) -> Result<Option<Release>> {
    ensure!(data.len() as u64 <= MAX_MANIFEST);
    let mut m: Manifest = serde_json::from_slice(data)?;
    let version = m
        .version
        .strip_prefix('v')
        .unwrap_or(&m.version)
        .to_string();
    if !candidate(&version, channel)? {
        return Ok(None);
    }
    let (link, digest, size): (Link, _, _) = match source {
        Source::Dizt => {
            let a = m.artifact.context("artifact")?;
            ensure!(
                m.channel.as_deref() == Some(channel.id())
                    && a.os == OS
                    && a.arch == ARCH
                    && a.filename == filename(&version)
                    && a.format == format().0
            );
            ensure!(a.kind == "universal" || (a.kind == "tauri" && OS != "windows"));
            ensure!(
                matches!(a.libc.as_str(), "n/a" | "not_applicable")
                    || (OS == "linux" && a.libc == libc())
            );
            ensure!((1..=MAX_PACKAGE).contains(&a.size_bytes));
            let h = a.digest.strip_prefix("sha256:").context("hash")?;
            ensure!(h.len() == 64 && h.bytes().all(|c| c.is_ascii_hexdigit()));
            (
                serde_json::from_slice(data)?,
                Some(a.digest),
                Some(a.size_bytes),
            )
        }
        Source::GitHub => {
            ensure!(channel == Channel::Stable);
            let platforms = m.direct.remove("platforms").context("platforms")?;
            let Some(entry) = platforms.as_object().context("platforms")?.get(&target()) else {
                return Ok(None);
            };
            (serde_json::from_value(entry.clone())?, None, None)
        }
    };
    check_url(&link.url, source, &version, digest.as_deref())?;
    signature(&link.signature, &version)?;
    let notes = m
        .notes
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(1200)
        .collect();
    Ok(Some(Release {
        version,
        notes,
        source,
        channel,
        url: link.url,
        signature: link.signature,
        digest,
        size,
    }))
}
fn libc() -> &'static str {
    if cfg!(target_env = "musl") {
        "musl"
    } else {
        "glibc"
    }
}
fn endpoint(source: Source, channel: Channel) -> String {
    match source {
        Source::Dizt => {
            let mut url = format!(
                "https://dizt.zro.li/api/v1/updates/zero/zremoteclient/{}/{OS}/{ARCH}/{VERSION}?format={}",
                channel.id(),
                format().0
            );
            if OS == "linux" {
                url.push_str(&format!("&libc={}", libc()));
            }
            url
        }
        Source::GitHub => format!("https://github.com/{REPO}/releases/latest/download/latest.json"),
    }
}
fn client(source: Source) -> Result<Client, Failure> {
    use reqwest::redirect::Policy;
    Client::builder()
        .https_only(true)
        .user_agent(concat!("zRemoteClient/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(7))
        .read_timeout(Duration::from_secs(15))
        .redirect(Policy::custom(move |attempt| {
            let u = attempt.url();
            if source == Source::GitHub
                && attempt.previous().len() < 4
                && u.scheme() == "https"
                && u.port().is_none()
                && u.username().is_empty()
                && u.password().is_none()
                && matches!(
                    u.host_str(),
                    Some(
                        "github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                    )
                )
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|_| Failure::Server)
}
fn net_error(e: reqwest::Error) -> Failure {
    use std::error::Error;
    // Do not turn a certificate, protocol or redirect error into a fallback.
    if e.is_timeout() {
        return Failure::Offline;
    }
    let mut inner = e.source();
    while let Some(err) = inner {
        if let Some(io) = err.downcast_ref::<std::io::Error>() {
            use std::io::ErrorKind::*;
            if matches!(
                io.kind(),
                ConnectionRefused
                    | ConnectionReset
                    | TimedOut
                    | NetworkUnreachable
                    | HostUnreachable
                    | NotConnected
                    | ConnectionAborted
            ) || (e.is_connect() && matches!(io.raw_os_error(), Some(11001 | 11002 | -2 | -3)))
            {
                return Failure::Offline;
            }
        }
        inner = err.source()
    }
    Failure::Server
}
fn status(code: StatusCode) -> Result<bool, Failure> {
    match code {
        StatusCode::OK => Ok(true),
        StatusCode::NO_CONTENT => Ok(false),
        c if c.is_server_error() => Err(Failure::Offline),
        _ => Err(Failure::Server),
    }
}
async fn query(source: Source, channel: Channel) -> Result<Option<Release>, Failure> {
    let mut res = client(source)?
        .get(endpoint(source, channel))
        .timeout(Duration::from_secs(16))
        .send()
        .await
        .map_err(net_error)?;
    if !status(res.status())? {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(net_error)? {
        if (bytes.len() + chunk.len()) as u64 > MAX_MANIFEST {
            return Err(Failure::Invalid);
        }
        bytes.extend_from_slice(&chunk);
    }
    parse(&bytes, source, channel).map_err(|_| Failure::Invalid)
}
fn backup(channel: Channel, github: bool, err: Failure) -> bool {
    channel == Channel::Stable && github && err == Failure::Offline
}
pub(super) async fn check(channel: Channel, github: bool) -> Result<Option<Release>, Failure> {
    resolve(channel, github, |source| query(source, channel)).await
}
async fn resolve<F: Future<Output = Result<Option<Release>, Failure>>>(
    channel: Channel,
    github: bool,
    mut request: impl FnMut(Source) -> F,
) -> Result<Option<Release>, Failure> {
    match request(Source::Dizt).await {
        Err(e) if backup(channel, github, e) => request(Source::GitHub).await,
        result => result,
    }
}

async fn download(r: &Release, dir: &Path) -> Result<(), Failure> {
    let mut res = client(r.source)?
        .get(&r.url)
        .timeout(Duration::from_secs(300))
        .send()
        .await
        .map_err(net_error)?;
    if !status(res.status())? || res.content_length().unwrap_or(0) > MAX_PACKAGE {
        return Err(Failure::Invalid);
    }
    let mut f = File::create(dir.join("payload")).map_err(|_| Failure::Disk)?;
    let mut len = 0;
    while let Some(chunk) = res.chunk().await.map_err(net_error)? {
        len += chunk.len() as u64;
        if len > r.size.unwrap_or(MAX_PACKAGE) {
            return Err(Failure::Invalid);
        }
        f.write_all(&chunk).map_err(|_| Failure::Disk)?;
    }
    f.sync_all().map_err(|_| Failure::Disk)
}
pub(super) async fn stage(mut r: Release, github: bool, dir: &Path) -> Result<Release, Failure> {
    if let Err(e) = download(&r, dir).await {
        if r.source != Source::Dizt || !backup(r.channel, github, e) {
            return Err(e);
        }
        let mirror = query(Source::GitHub, r.channel).await?.ok_or(e)?;
        if mirror.version != r.version {
            return Err(Failure::Invalid);
        }
        download(&mirror, dir).await?;
        // Keep the original digest and signature even when the bytes came from GitHub.
        r.source = Source::GitHub;
    }
    let path = dir.join("payload");
    tokio::task::spawn_blocking(move || {
        let mut file = File::open(path).map_err(|_| Failure::Disk)?;
        r.verify(&mut file).map_err(|_| Failure::Signature)?;
        Ok(r)
    })
    .await
    .map_err(|_| Failure::Disk)?
}

impl Release {
    pub(super) fn verify(&self, reader: impl Read) -> Result<()> {
        self.verify_with(reader, PUBLIC_KEY)
    }
    fn verify_with(&self, mut reader: impl Read, key: &str) -> Result<()> {
        ensure!(candidate(&self.version, self.channel)?);
        let sig = signature(&self.signature, &self.version)?;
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
        ensure!(total > 0 && self.size.is_none_or(|n| n == total));
        verifier.finalize()?;
        if let Some(expected) = &self.digest {
            ensure!(*expected == format!("sha256:{:x}", hash.finalize()))
        }
        Ok(())
    }
}
