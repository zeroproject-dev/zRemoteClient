//! Only the OS vault receives the secret. No command-line passwords or file fallback.
use crate::session::Profile;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub type Secret = Zeroizing<String>;
pub type Result<T> = std::result::Result<T, &'static str>;
const UNAVAILABLE: &str = "No se pudo acceder al almacén de contraseñas del sistema.";
const MISSING: &str = "No se encontró la contraseña. Escríbela de nuevo o elige Olvidar.";

pub fn new_id() -> Result<String> {
    let mut bytes = [0u8; 16];
    rustls::crypto::aws_lc_rs::default_provider()
        .secure_random
        .fill(&mut bytes)
        .map_err(|_| UNAVAILABLE)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

// The caller cannot specify an OS vault target via a catalog. Rebinding a profile
// to another destination, account or authentication mode makes the key unusable.
pub fn key(p: &Profile) -> Option<String> {
    let id = p.credential_id.as_deref()?;
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut hash = Sha256::new();
    hash.update(id);
    hash.update([u8::from(p.nla)]);
    hash.update(p.target()?);
    hash.update([0]);
    hash.update(p.username.trim());
    Some(format!(
        "{}/RDP/{:x}",
        crate::identity::STORAGE,
        hash.finalize()
    ))
}

pub use os::{delete, read, store};

#[cfg(windows)]
mod os {
    use super::*;
    use windows_sys::Win32::{
        Foundation::{ERROR_NOT_FOUND, GetLastError},
        Security::Credentials::*,
    };
    use zeroize::Zeroize;

    // Parallel updates of different targets have produced stale reads on
    // Windows. Keep each write and its read-back together on the worker.
    fn access() -> Result<std::sync::MutexGuard<'static, ()>> {
        static VAULT: std::sync::Mutex<()> = std::sync::Mutex::new(());
        VAULT.lock().map_err(|_| UNAVAILABLE)
    }

    fn target(key: &str) -> Vec<u16> {
        key.encode_utf16().chain([0]).collect()
    }

    pub fn store(key: &str, secret: &str) -> Result<()> {
        if secret.is_empty() || secret.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
            return Err("La contraseña no tiene un tamaño válido para el almacén de Windows.");
        }
        let mut name = target(key);
        let mut bytes = Zeroizing::new(secret.as_bytes().to_vec());
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: name.as_mut_ptr(),
            CredentialBlob: bytes.as_mut_ptr(),
            CredentialBlobSize: bytes.len() as u32,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        let _guard = access()?;
        // SAFETY: the name and blob are owned until the synchronous write returns.
        if unsafe { CredWriteW(&credential, 0) } == 0 {
            return Err(UNAVAILABLE);
        }
        // New passwords are staged under a fresh key. Don't commit the new
        // reference or discard the previous one until the value can be read.
        if !retry_missing(|| read_once(&name)).is_ok_and(|saved| saved.as_str() == secret) {
            let _ = delete_entry(&name);
            return Err(
                "Windows no pudo confirmar el guardado de la contraseña. Vuelve a intentarlo.",
            );
        }
        Ok(())
    }

    pub fn read(key: &str) -> Result<Secret> {
        let name = target(key);
        let _guard = access()?;
        retry_missing(|| read_once(&name))
    }

    fn retry_missing(mut lookup: impl FnMut() -> Result<Secret>) -> Result<Secret> {
        // A just-written Windows credential can briefly appear missing. This
        // runs on the vault worker and never repeats network authentication.
        match lookup() {
            Err(MISSING) => {
                std::thread::sleep(std::time::Duration::from_millis(60));
                lookup()
            }
            other => other,
        }
    }

    #[test]
    fn retries_only_a_missing_local_entry_once() {
        let mut entries = [Err(MISSING), Ok(Secret::new("fixture".into()))].into_iter();
        assert!(retry_missing(|| entries.next().unwrap()).is_ok());
        let mut errors = [Err(MISSING), Err(MISSING)].into_iter();
        assert!(matches!(
            retry_missing(|| errors.next().unwrap()),
            Err(MISSING)
        ));
        assert!(errors.next().is_none());
        let mut locked = [Err(UNAVAILABLE)].into_iter();
        assert!(matches!(
            retry_missing(|| locked.next().unwrap()),
            Err(UNAVAILABLE)
        ));
    }

    fn read_once(name: &[u16]) -> Result<Secret> {
        let mut item = std::ptr::null_mut();
        // SAFETY: CredReadW returns one allocation owned by the caller on success.
        unsafe {
            if CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut item) == 0 {
                return Err(if GetLastError() == ERROR_NOT_FOUND {
                    MISSING
                } else {
                    UNAVAILABLE
                });
            }
            let c = &*item;
            let result = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
                Err(MISSING)
            } else {
                let bytes =
                    std::slice::from_raw_parts_mut(c.CredentialBlob, c.CredentialBlobSize as usize);
                let secret = std::str::from_utf8(bytes)
                    .map(|s| Zeroizing::new(s.to_owned()))
                    .map_err(|_| MISSING);
                bytes.zeroize();
                secret
            };
            CredFree(item.cast());
            result
        }
    }
    pub fn delete(key: &str) -> Result<()> {
        let _guard = access()?;
        delete_entry(&target(key))
    }
    fn delete_entry(name: &[u16]) -> Result<()> {
        // SAFETY: name is a live, NUL-terminated string; deleting a missing item is idempotent.
        unsafe {
            if CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) == 0
                && GetLastError() != ERROR_NOT_FOUND
            {
                return Err(UNAVAILABLE);
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod os {
    use super::*;
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    const TOOL: &str = "Se necesita secret-tool (libsecret) y un llavero desbloqueado.";
    fn command(op: &str, key: &str) -> Command {
        let mut cmd = Command::new("/usr/bin/secret-tool");
        cmd.arg(op);
        if op == "store" {
            cmd.arg(format!("--label={} RDP", crate::identity::PRODUCT));
        }
        cmd.args(["application", crate::identity::STORAGE, "profile", key])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::null());
        cmd
    }
    pub fn store(key: &str, secret: &str) -> Result<()> {
        let mut child = command("store", key)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| TOOL)?;
        let written = child.stdin.take().ok_or(TOOL)?.write_all(secret.as_bytes());
        let status = child.wait().map_err(|_| TOOL)?;
        if written.is_ok() && status.success() {
            Ok(())
        } else {
            Err(TOOL)
        }
    }
    pub fn read(key: &str) -> Result<Secret> {
        let output = command("lookup", key)
            .stdout(Stdio::piped())
            .output()
            .map_err(|_| TOOL)?;
        let bytes = Zeroizing::new(output.stdout);
        if !output.status.success() || bytes.is_empty() {
            return Err(MISSING);
        }
        std::str::from_utf8(&bytes)
            .map(|s| Zeroizing::new(s.to_owned()))
            .map_err(|_| MISSING)
    }
    pub fn delete(key: &str) -> Result<()> {
        let status = command("clear", key).status().map_err(|_| TOOL)?;
        if status.success() { Ok(()) } else { Err(TOOL) }
    }
}

#[cfg(target_os = "macos")]
mod os {
    use super::*;
    use security_framework::passwords::*;
    const SERVICE: &str = crate::identity::STORAGE;
    pub fn store(key: &str, secret: &str) -> Result<()> {
        set_generic_password(SERVICE, key, secret.as_bytes()).map_err(|_| UNAVAILABLE)
    }
    pub fn read(key: &str) -> Result<Secret> {
        let bytes = Zeroizing::new(get_generic_password(SERVICE, key).map_err(|_| MISSING)?);
        std::str::from_utf8(&bytes)
            .map(|s| Zeroizing::new(s.to_owned()))
            .map_err(|_| MISSING)
    }
    pub fn delete(key: &str) -> Result<()> {
        match delete_generic_password(SERVICE, key) {
            Ok(_) => Ok(()),
            Err(e) if e.code() == -25300 => Ok(()),
            Err(_) => Err(UNAVAILABLE),
        }
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod os {
    use super::*;
    pub fn store(_: &str, _: &str) -> Result<()> {
        Err(UNAVAILABLE)
    }
    pub fn read(_: &str) -> Result<Secret> {
        Err(MISSING)
    }
    pub fn delete(_: &str) -> Result<()> {
        Err(UNAVAILABLE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_profile_still_resolves_the_original_credential() {
        // Local catalog fixture from before bundle IDs. No vault access is needed.
        let profile: Profile = serde_json::from_str(
            r#"{
            "name":"Office","server":"DEMO.local","username":"lab","nla":true,
            "credential_id":"0123456789abcdef0123456789abcdef"
        }"#,
        )
        .unwrap();
        assert_eq!(
            key(&profile).as_deref(),
            Some(
                "zRemoteClient/RDP/28c8d0bf078adfe81cf0123d1fd0a28486784f0c548e9627cdd09b22cf80d06f"
            )
        );
    }

    #[test]
    fn isolated_by_endpoint_account_and_authentication() {
        let mut p = Profile {
            server: "demo.local".into(),
            username: "lab".into(),
            credential_id: Some(new_id().unwrap()),
            ..Default::default()
        };
        let reference = key(&p).unwrap();
        p.server = "DEMO.local:3389".into();
        assert_eq!(key(&p).unwrap(), reference);
        p.server = "demo.local:3390".into();
        assert_ne!(key(&p).unwrap(), reference);
        p.server = "demo.local".into();
        p.username = "other".into();
        assert_ne!(key(&p).unwrap(), reference);
        p.username = "lab".into();
        p.nla = true;
        assert_ne!(key(&p).unwrap(), reference);
    }
    #[cfg(windows)]
    #[test]
    fn temporary_windows_credential_round_trip() {
        let target = format!("zRemoteClient/Test/{}", new_id().unwrap());
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = delete(&self.0);
            }
        }
        let _guard = Cleanup(target.clone());
        store(&target, "prueba á水").unwrap();
        assert_eq!(read(&target).unwrap().as_str(), "prueba á水");
        store(&target, "prueba 2").unwrap();
        assert_eq!(read(&target).unwrap().as_str(), "prueba 2");
        delete(&target).unwrap();
        assert!(read(&target).is_err());
    }
}
