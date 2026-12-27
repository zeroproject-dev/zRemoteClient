use super::*;
use serde_json::json;
fn fixtures() -> serde_json::Value {
    serde_json::from_str(include_str!("fixtures.json")).unwrap()
}
pub(in crate::updates) fn sample() -> Release {
    let f = fixtures();
    parse(&serde_json::to_vec(&json!({"version":"v0.3.0","platforms":{(target()):{
        "signature":f[target()],"url":format!("https://github.com/{REPO}/releases/download/v0.3.0/{}",filename("0.3.0"))
    }}})).unwrap(),Source::GitHub,Channel::Stable).unwrap().unwrap()
}
#[test]
fn tauri_cli_fixture_requires_matching_signature_filename_and_version() {
    let mut r = sample();
    let f = fixtures();
    let key = f["key"].as_str().unwrap();
    let bytes = b"fixture-v3".as_slice();
    r.verify_with(bytes, key).unwrap();
    assert!(r.verify(bytes).is_err()); // throwaway signing identity, never trusted
    assert!(r.verify_with(b"fixture-v4".as_slice(), key).is_err());
    r.version = "0.4.0".into();
    assert!(r.verify_with(bytes, key).is_err());
    assert!(PublicKey::decode(&decoded(PUBLIC_KEY).unwrap()).is_ok());
}
#[test]
fn dizt_checks_target_size_and_digest_before_install() {
    let bytes = b"fixture-v3".as_slice();
    let d = format!("sha256:{:x}", Sha256::digest(bytes));
    let name = filename("0.3.0");
    let mut m = json!({"version":"0.3.0","channel":"stable","signature":fixtures()[target()],
        "url":format!("https://dizt.zro.li/api/v1/blobs/{d}/{name}"),
        "artifact":{"filename":name,"os":OS,"arch":ARCH,"size_bytes":bytes.len(),"format":format().0,
        "kind":"universal","libc":"n/a","digest":d}});
    let read = |v: &serde_json::Value| {
        parse(
            &serde_json::to_vec(v).unwrap(),
            Source::Dizt,
            Channel::Stable,
        )
    };
    let mut r = read(&m).unwrap().unwrap();
    let f = fixtures();
    let key = f["key"].as_str().unwrap();
    r.verify_with(bytes, key).unwrap();
    r.size = Some(1);
    assert!(r.verify_with(bytes, key).is_err());
    r.size = None;
    r.digest = Some(format!("sha256:{}", "a".repeat(64)));
    assert!(r.verify_with(bytes, key).is_err());
    m["artifact"]["os"] = json!("other");
    assert!(read(&m).is_err());
    m["artifact"]["os"] = json!(OS);
    m["url"] = json!("https://dizt.zro.li.example.org/file");
    assert!(read(&m).is_err());
}
#[test]
fn fallback_is_limited_to_transient_failures_on_stable() {
    assert_eq!(status(StatusCode::NO_CONTENT), Ok(false));
    assert_eq!(status(StatusCode::OK), Ok(true));
    let temporary = status(StatusCode::SERVICE_UNAVAILABLE).unwrap_err();
    assert!(backup(Channel::Stable, true, temporary));
    assert!(!backup(Channel::Stable, false, temporary));
    assert!(!backup(Channel::Beta, true, temporary));
    for e in [
        status(StatusCode::NOT_FOUND).unwrap_err(),
        Failure::Signature,
        Failure::Invalid,
        Failure::Disk,
    ] {
        assert!(!backup(Channel::Stable, true, e))
    }
    assert!(!candidate(VERSION, Channel::Stable).unwrap());
    assert!(!candidate("0.1.0", Channel::Stable).unwrap());
    assert!(candidate("1.0.0-rc.1", Channel::Stable).is_err());
    assert!(candidate("1.0.0-rc.1", Channel::Beta).unwrap());
    assert!(
        check_url(
            "http://github.com/zeroproject-dev/zRemoteClient/releases/download/v0.3.0/evil.exe",
            Source::GitHub,
            "0.3.0",
            None
        )
        .is_err()
    );
}
#[tokio::test]
async fn queries_dizt_first_and_never_bypasses_a_pause_or_invalid_manifest() {
    for first in [
        Ok(None),
        Err(Failure::Offline),
        Err(Failure::Invalid),
        Err(Failure::Server),
    ] {
        let mut called = Vec::new();
        let answer = resolve(Channel::Stable, true, |src| {
            called.push(src);
            std::future::ready(if src == Source::Dizt {
                first.clone()
            } else {
                Ok(Some(sample()))
            })
        })
        .await;
        if matches!(first, Err(Failure::Offline)) {
            assert_eq!(called, [Source::Dizt, Source::GitHub]);
            assert_eq!(answer.unwrap().unwrap().source, Source::GitHub);
        } else {
            assert_eq!(called, [Source::Dizt]);
            assert_eq!(answer.err(), first.err());
        }
    }
}
#[tokio::test]
#[ignore = "read-only check against the public signed update feed"]
async fn live_dizt() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let _ = query(Source::Dizt, Channel::Stable).await.unwrap();
}
