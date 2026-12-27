//! Remember only exceptions explicitly approved for a single RDP endpoint.
use crate::{profiles, session::Profile};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, fs, io::ErrorKind, path::Path, sync::mpsc::SyncSender};

type Exceptions = BTreeMap<String, String>;

fn read(path: &Path) -> Result<Exceptions> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Exceptions::new()),
        Err(e) => Err(e.into()),
    }
}

fn file() -> Result<std::path::PathBuf> {
    Ok(profiles::file()
        .context("Sin directorio local")?
        .with_file_name("certificados.json"))
}

pub struct Challenge {
    pub fingerprint: String,
    pub gateway: bool,
    pub previous: Option<String>,
    pub remember: bool,
    pub error: Option<&'static str>,
    pub reply: SyncSender<bool>,
}

impl Challenge {
    #[cfg(any(test, feature = "test-desktop"))]
    pub fn review(profile: &Profile, fingerprint: String, reply: SyncSender<bool>) -> Option<Self> {
        Self::for_peer(profile, fingerprint, reply, false)
    }
    pub fn for_peer(
        profile: &Profile,
        fingerprint: String,
        reply: SyncSender<bool>,
        gateway: bool,
    ) -> Option<Self> {
        let known = file().and_then(|path| read(&path));
        let previous = known
            .as_ref()
            .ok()
            .and_then(|map| map.get(&profile.certificate_name(gateway)?).cloned());
        if previous.as_ref() == Some(&fingerprint) {
            let _ = reply.try_send(true);
            return None;
        }
        Some(Self {
            fingerprint,
            gateway,
            previous,
            remember: false,
            reply,
            error: known.is_err().then_some(
                "No se pudo leer el registro de certificados. Verifica la huella antes de aceptar.",
            ),
        })
    }
    pub fn save(&self, profile: &Profile) -> Result<()> {
        let path = file()?;
        let key = profile
            .certificate_name(self.gateway)
            .context("Destino sin dirección")?;
        let mut pins = read(&path)?;
        // Two tabs can be challenging different certificates at the same time.
        ensure!(
            pins.get(&key) == self.previous.as_ref() || pins.get(&key) == Some(&self.fingerprint),
            "Se modificó la huella guardada"
        );
        pins.insert(key, self.fingerprint.clone());
        profiles::write_json(&path, &pins)
    }
}
