//! Public identity and the independent on-disk namespace of existing installations.
pub const ID: &str = env!("ZRC_IDENTIFIER");
pub const PRODUCT: &str = env!("ZRC_PRODUCT");
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

// These keys predate the bundle ID. Changing them would orphan catalogs and vault entries.
pub const STORAGE: &str = "zRemoteClient";

pub fn directories() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from("", "", STORAGE)
}

#[cfg(windows)]
pub const WINDOWS_EXE: &str = concat!(env!("ZRC_PRODUCT"), ".exe");
#[cfg(windows)]
pub const PORTABLE_MARKER: &str = concat!(env!("ZRC_PRODUCT"), ".portable");
#[cfg(target_os = "macos")]
pub const MAC_BUNDLE: &str = concat!(env!("ZRC_PRODUCT"), ".app");
#[cfg(target_os = "macos")]
pub const MAC_EXECUTABLE: &str = concat!("Contents/MacOS/", env!("CARGO_PKG_NAME"));

#[cfg(windows)]
pub fn identify_process() -> std::io::Result<()> {
    let id: Vec<u16> = ID.encode_utf16().chain([0]).collect();
    // SAFETY: the buffer is NUL-terminated and lives through the synchronous call.
    let hr = unsafe {
        windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(id.as_ptr())
    };
    if hr < 0 {
        Err(std::io::Error::from_raw_os_error(hr))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_identity_is_independent_of_legacy_data() {
        assert_eq!(ID, "bo.zero.zremoteclient");
        assert_eq!(env!("ZRC_BRAND"), "Zero");
        assert_eq!(STORAGE, "zRemoteClient");
        let old = directories::ProjectDirs::from("", "", "zRemoteClient");
        assert_eq!(
            directories().as_ref().map(|d| d.config_dir().to_owned()),
            old.as_ref().map(|d| d.config_dir().to_owned())
        );
    }

    #[cfg(windows)]
    #[test]
    fn shell_sees_the_product_id() {
        use windows_sys::Win32::{
            System::Com::CoTaskMemFree, UI::Shell::GetCurrentProcessExplicitAppUserModelID,
        };
        identify_process().unwrap();
        let mut buffer = std::ptr::null_mut();
        // SAFETY: the shell allocates a NUL-terminated string owned by this caller.
        unsafe {
            assert_eq!(GetCurrentProcessExplicitAppUserModelID(&mut buffer), 0);
            assert!(!buffer.is_null());
            let mut n = 0;
            while *buffer.add(n) != 0 {
                n += 1;
            }
            let actual = String::from_utf16_lossy(std::slice::from_raw_parts(buffer, n));
            CoTaskMemFree(buffer.cast());
            assert_eq!(actual, ID);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_bundle_matches_the_updater() {
        let info = include_str!(concat!(env!("OUT_DIR"), "/Info.plist"));
        let binary = env!("CARGO_PKG_NAME");
        assert_eq!(MAC_BUNDLE, format!("{PRODUCT}.app"));
        assert_eq!(MAC_EXECUTABLE, format!("Contents/MacOS/{binary}"));
        for (key, value) in [
            ("CFBundleIdentifier", ID),
            ("CFBundleExecutable", binary),
            ("CFBundleName", PRODUCT),
            (
                "CFBundleShortVersionString",
                VERSION.split(['-', '+']).next().unwrap(),
            ),
        ] {
            assert!(info.contains(&format!("<key>{key}</key><string>{value}</string>")));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn desktop_entry_matches_windows_and_executable() {
        let entry = include_str!(concat!(
            env!("OUT_DIR"),
            "/",
            env!("ZRC_IDENTIFIER"),
            ".desktop"
        ));
        assert_eq!(
            crate::windows::settings().platform_specific.application_id,
            ID
        );
        for field in [
            format!("StartupWMClass={ID}"),
            format!("Icon={ID}"),
            format!("Name={PRODUCT}"),
            format!("Exec={} %f", env!("CARGO_PKG_NAME")),
        ] {
            assert!(entry.lines().any(|line| line == field));
        }
    }
}
