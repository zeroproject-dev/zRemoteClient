use super::*;
#[cfg(target_os = "linux")]
#[test]
fn appimage_rejects_non_images_and_preserves_executable_mode() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("client.AppImage");
    assert!(extract(b"not-an-image", &file, tmp.path()).is_err());
    let data = b"\x7fELF\x02\x01\x01\0AI\x02";
    let files = extract(data, &file, tmp.path()).unwrap();
    assert_eq!(files, [PathBuf::from("client.AppImage")]);
    assert_eq!(
        fs::metadata(file).unwrap().permissions().mode() & 0o777,
        0o755
    );
}
#[test]
fn every_instance_must_exit_before_swapping() {
    let tmp = tempfile::tempdir().unwrap();
    let first = lock(tmp.path()).unwrap();
    let second = lock(tmp.path()).unwrap();
    let worker = lock(tmp.path()).unwrap();
    first.try_lock_shared().unwrap();
    second.try_lock_shared().unwrap();
    drop(first);
    assert!(worker.try_lock().is_err());
    drop(second);
    worker.try_lock().unwrap();
}
#[test]
fn restores_previous_files_if_probe_fails_and_preserves_unrelated_files() {
    for ok in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let staging = tempfile::tempdir_in(root).unwrap();
        fs::write(root.join("app"), b"old").unwrap();
        fs::write(root.join("user"), b"personal").unwrap();
        fs::write(staging.path().join("app"), b"new").unwrap();
        fs::write(staging.path().join("extra"), b"extra").unwrap();
        let result = swap(root, staging, &["extra".into(), "app".into()], || {
            assert_eq!(fs::read(root.join("app"))?, b"new");
            ensure!(ok);
            Ok(())
        });
        assert_eq!(result.is_ok(), ok);
        assert_eq!(
            fs::read(root.join("app")).unwrap(),
            if ok { b"new" } else { b"old" }
        );
        assert_eq!(fs::read(root.join("user")).unwrap(), b"personal");
        assert_eq!(root.join("extra").exists(), ok);
    }
}
#[test]
fn partial_replacement_rolls_back_before_probe() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let stage = tempfile::tempdir_in(root).unwrap();
    fs::write(root.join("app"), "old").unwrap();
    fs::write(stage.path().join("app"), "new").unwrap();
    assert!(swap(root, stage, &["app".into(), "missing".into()], || panic!()).is_err());
    assert_eq!(fs::read(root.join("app")).unwrap(), b"old");
}
#[cfg(windows)]
#[test]
fn never_extracts_unknown_or_escaping_paths() {
    for file in ["../outside.exe", "other.exe", "zRemoteClient.exe"] {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file(file, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"bytes").unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        let tmp = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir_in(tmp.path()).unwrap();
        assert!(extract(&bytes, tmp.path(), stage.path()).is_err());
        assert!(!tmp.path().join("outside.exe").exists());
    }
}
