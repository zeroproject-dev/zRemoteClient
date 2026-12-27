//! On older Mesa lavapipe, Vulkan can create a surface successfully and
//! still present only black pixels. GraphicsCreationFailed never fires.
use std::{env, fs, path::Path};

fn legacy_lavapipe(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name == "lvp_icd.json" || name.starts_with("lvp_icd.")) || !name.ends_with(".json") {
            return false;
        }
        fs::read(entry.path())
            .ok()
            .and_then(|data| serde_json::from_slice::<serde_json::Value>(&data).ok())
            .is_some_and(|json| json["ICD"]["api_version"] == "1.1.230")
    })
}

pub fn backend() -> &'static str {
    // Only affect software X11 sessions with the known ICD and Mesa EGL.
    // Never override the user's Vulkan driver or a render-capable device.
    if env::var_os("DISPLAY").is_some()
        && [
            "WAYLAND_DISPLAY",
            "WAYLAND_SOCKET",
            "VK_ICD_FILENAMES",
            "VK_DRIVER_FILES",
        ]
        .iter()
        .all(|name| env::var_os(name).is_none())
        && !env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"))
        && !["/dev/dri", "/dev/nvidiactl", "/dev/dxg"]
            .iter()
            .any(|name| Path::new(name).exists())
        && Path::new("/usr/share/glvnd/egl_vendor.d/50_mesa.json").exists()
        && legacy_lavapipe(Path::new("/usr/share/vulkan/icd.d"))
    {
        "gl"
    } else {
        "vulkan"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn applies_only_to_known_software_driver_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let old = r#"{"ICD":{"api_version":"1.1.230"}}"#;
        fs::write(path.join("intel_icd.x86_64.json"), old).unwrap();
        fs::write(path.join("lvp_icd.json"), "unreadable").unwrap();
        fs::write(
            path.join("lvp_icd.i686.json"),
            old.replace("1.1.230", "1.3.296"),
        )
        .unwrap();
        assert!(!legacy_lavapipe(path));
        fs::write(path.join("lvp_icd.x86_64.json"), old).unwrap();
        assert!(legacy_lavapipe(path));
    }
}
