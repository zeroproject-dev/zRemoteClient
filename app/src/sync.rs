//! On-demand synchronization over a folder the user already shares.
//! No network service, remembered passphrase or background file watcher.
mod envelope;
use crate::{App, Job, Message, Profile, Task, profiles, spaces, templates, workspace::Dialog};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "Clave incorrecta o archivo de sincronización dañado.";
const IO: &str = "No se pudo acceder a la carpeta de sincronización.";
const CHANGED: &str = "Los datos cambiaron desde la revisión. Vuelve a comparar.";
const LOCAL: &str =
    "No se pudo guardar la configuración local. Revisa los permisos y vuelve a comparar.";
const SHORT: &str = "Usa una frase de al menos 12 caracteres.";
const FILENAME: &str = "zRemoteClient.zrcsync";

#[derive(Clone, Serialize, Deserialize)]
struct Interface {
    language: crate::Language,
    appearance: crate::Appearance,
    bindings: crate::bindings::Bindings,
    mode: crate::Mode,
}
#[derive(Clone, Serialize, Deserialize)]
struct Catalog {
    profiles: Vec<Profile>,
    spaces: Vec<spaces::Saved>,
    templates: templates::Book,
    folders: Vec<String>,
    interface: Interface,
}
fn identity(p: &Profile) -> (String, String, String, String, bool, String) {
    (
        p.target().unwrap_or_default(),
        p.username.trim().into(),
        p.name.clone(),
        p.folder.clone(),
        p.nla,
        p.engine.to_string(),
    )
}
fn json<T: Serialize + ?Sized>(items: &T) -> Result<Vec<u8>> {
    serde_json::to_vec(items).map_err(|_| INVALID)
}
impl Catalog {
    fn from_app(a: &App) -> Result<Self> {
        if a.unreadable || a.desk.spaces.unreadable || a.templates.broken || a.prefs_error {
            return Err(LOCAL);
        }
        let mut snap = Self {
            profiles: a.saved.clone(),
            spaces: a.desk.spaces.items.clone(),
            templates: a.templates.clone(),
            folders: a.prefs.folders.clone(),
            interface: Interface {
                language: a.prefs.language,
                appearance: a.prefs.appearance,
                bindings: a.prefs.bindings.clone(),
                mode: a.prefs.mode,
            },
        };
        snap.clean()?;
        Ok(snap)
    }
    fn clean(&mut self) -> Result<()> {
        if self.profiles.len() > 10000
            || self.spaces.len() > 1000
            || !self.spaces.iter().all(spaces::Saved::valid)
        {
            return Err(INVALID);
        }
        let mut seen = BTreeSet::new();
        for p in &mut self.profiles {
            if p.endpoint().is_none() || !seen.insert(identity(p)) {
                return Err(INVALID);
            }
            p.sharing = Default::default();
            p.microphone = false;
            p.all_screens = false;
            p.credential_id = None;
            p.last_used = 0;
            p.route.review = !p.route.direct();
        }
        Ok(())
    }
    fn merge(&mut self, other: Self, prefer_file: bool) -> Result<usize> {
        let mut conflicts = 0;
        fn merge_rows<T: Serialize, K: Ord>(
            here: &mut Vec<T>,
            there: Vec<T>,
            key: impl Fn(&T) -> K,
            prefer_file: bool,
        ) -> Result<usize> {
            let mut conflicts = 0;
            let mut index: BTreeMap<_, _> =
                here.iter().enumerate().map(|(i, t)| (key(t), i)).collect();
            for incoming in there {
                let id = key(&incoming);
                if let Some(i) = index.get(&id).copied() {
                    if json(&here[i])? != json(&incoming)? {
                        conflicts += 1;
                        if prefer_file {
                            here[i] = incoming;
                        }
                    }
                } else {
                    index.insert(id, here.len());
                    here.push(incoming);
                }
            }
            Ok(conflicts)
        }
        conflicts += merge_rows(&mut self.profiles, other.profiles, identity, prefer_file)?;
        conflicts += merge_rows(
            &mut self.spaces,
            other.spaces,
            |s| s.name.to_lowercase(),
            prefer_file,
        )?;
        conflicts += self.templates.merge(other.templates, prefer_file);
        if json(&self.interface)? != json(&other.interface)? {
            conflicts += 1;
            if prefer_file {
                self.interface = other.interface;
            }
        }
        for name in other.folders {
            if !self.folders.contains(&name) {
                self.folders.push(name);
            }
        }
        self.templates.resolve(&mut self.profiles);
        self.clean()?;
        Ok(conflicts)
    }
    fn restore_local(&mut self, saved: &[Profile]) {
        let local: BTreeMap<_, _> = saved.iter().map(|p| (identity(p), p)).collect();
        for p in &mut self.profiles {
            if let Some(old) = local.get(&identity(p)) {
                p.credential_id.clone_from(&old.credential_id);
                p.microphone = old.microphone;
                p.all_screens = old.all_screens;
                if p.all_screens {
                    p.resolution = None;
                }
                p.sharing.clone_from(&old.sharing);
                p.route.review = old.route.review;
                p.last_used = old.last_used;
            }
        }
    }
}

pub struct Plan {
    path: PathBuf,
    previous: Option<Vec<u8>>,
    sealed: Vec<u8>,
    before: Vec<u8>,
    merged: Catalog,
    pub conflicts: usize,
    pub added: usize,
}
impl Plan {
    pub fn creating(&self) -> bool {
        self.previous.is_none()
    }
    pub fn counts(&self) -> (usize, usize, usize) {
        (
            self.merged.profiles.len(),
            self.merged.spaces.len(),
            self.merged.templates.count(),
        )
    }
    fn prepare(
        mut local: Catalog,
        folder: String,
        pass: Zeroizing<String>,
        prefer_file: bool,
    ) -> Result<Self> {
        if pass.trim().chars().count() < 12 || pass.len() > 4096 {
            return Err(SHORT);
        }
        let dir = Path::new(folder.trim().trim_matches('"'));
        if !dir.is_absolute() || !dir.is_dir() {
            return Err(IO);
        }
        let path = dir.join(FILENAME);
        let previous = envelope::read(&path)?;
        let before = json(&local)?;
        let old = local.profiles.len();
        let mut conflicts = 0;
        if let Some(bytes) = previous.as_ref() {
            let mut body = Zeroizing::new(bytes.clone());
            let mut remote: Catalog =
                serde_json::from_slice(envelope::open(&pass, &mut body)?).map_err(|_| INVALID)?;
            remote.clean()?;
            conflicts = local.merge(remote, prefer_file)?;
        }
        let sealed = envelope::seal(&pass, json(&local)?)?;
        Ok(Self {
            path,
            previous,
            sealed,
            before,
            conflicts,
            added: local.profiles.len() - old,
            merged: local,
        })
    }
    fn current(&self, a: &App) -> Result<()> {
        if self.before != json(&Catalog::from_app(a)?)? {
            return Err(CHANGED);
        }
        Ok(())
    }
    fn publish(&self) -> Result<()> {
        envelope::publish(&self.path, self.previous.as_deref(), &self.sealed)
    }
    fn apply(&self, a: &mut App) -> Result<()> {
        self.current(a)?;
        let mut data = self.merged.clone();
        data.restore_local(&a.saved);
        let mut prefs = a.prefs.clone();
        prefs.folders = data.folders;
        prefs.language = data.interface.language;
        prefs.appearance = data.interface.appearance;
        prefs.mode = data.interface.mode;
        prefs.bindings = data.interface.bindings;
        let root = profiles::file().ok_or(LOCAL)?;
        let files = [
            (
                root.with_file_name("plantillas.json"),
                json(&data.templates)?,
            ),
            (root.with_file_name("espacios.json"), json(&data.spaces)?),
            (root.with_file_name("interfaz.json"), json(&prefs)?),
            (root, json(&data.profiles)?),
        ];
        commit_local(&files)?;
        a.saved = data.profiles;
        a.templates = data.templates;
        a.desk.spaces.items = data.spaces;
        a.prefs = prefs;
        for child in a.windows.values_mut() {
            child.prefs.clone_from(&a.prefs);
        }
        crate::locale::apply(a.prefs.language, a.prefs.appearance);
        a.monitor.reset();
        a.desk.tab_menu = None;
        Ok(())
    }
}

// Stage each file in its own directory. Never place a plaintext temporary file
// alongside the encrypted copy. Restore previous bytes on a partial failure.
fn commit_local(files: &[(PathBuf, Vec<u8>)]) -> Result<()> {
    use std::io::Write;
    let mut ready = Vec::new();
    let mut backup = Vec::new();
    for (path, data) in files {
        let dir = path.parent().ok_or(LOCAL)?;
        std::fs::create_dir_all(dir).map_err(|_| LOCAL)?;
        let stage = |bytes: &[u8]| -> Result<tempfile::NamedTempFile> {
            let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| LOCAL)?;
            tmp.write_all(bytes)
                .and_then(|_| tmp.as_file().sync_all())
                .map_err(|_| LOCAL)?;
            Ok(tmp)
        };
        backup.push(match std::fs::read(path) {
            Ok(bytes) => Some(stage(&bytes)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err(LOCAL),
        });
        ready.push(stage(data)?);
    }
    for (i, file) in ready.into_iter().enumerate() {
        if file.persist(&files[i].0).is_err() {
            for ((path, _), previous) in files.iter().zip(backup).take(i) {
                if let Some(saved) = previous {
                    let _ = saved.persist(path);
                } else {
                    let _ = std::fs::remove_file(path);
                }
            }
            return Err(LOCAL);
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct Panel {
    pub folder: String,
    pub pass: Zeroizing<String>,
    pub prefer_file: bool,
    pub plan: Option<Arc<Plan>>,
    pub busy: bool,
    pub done: bool,
    id: u64,
}
#[derive(Clone)]
pub enum Action {
    Folder(String),
    Pick,
    Chosen(u64, Result<Option<String>>),
    Phrase(Zeroizing<String>),
    PreferFile(bool),
    Compare,
    Prepared(u64, Result<Arc<Plan>>),
    Apply,
    Published(u64, Result<()>),
}
impl Panel {
    pub fn reset(&mut self) {
        *self = Self {
            folder: std::mem::take(&mut self.folder),
            id: self.id.wrapping_add(1),
            ..Default::default()
        };
    }
}
impl App {
    pub fn synchronize(&mut self, action: Action) -> Job {
        use Action::*;
        if self.desk.dialog != Some(Dialog::Sync) {
            return Task::none();
        }
        let s = &mut self.desk.sync;
        if s.busy && !matches!(action, Prepared(..) | Published(..) | Chosen(..)) {
            return Task::none();
        }
        let ticket = s.id;
        match action {
            Prepared(id, outcome) if id == ticket && s.busy => {
                s.busy = false;
                match outcome {
                    Ok(plan) => s.plan = Some(plan),
                    Err(e) => self.desk.error = Some(e.into()),
                }
            }
            Published(id, outcome) if id == ticket && s.busy => {
                s.busy = false;
                let Some(plan) = s.plan.take() else {
                    return Task::none();
                };
                match outcome.and_then(|_| plan.apply(self)) {
                    Ok(()) => {
                        self.desk.sync.pass = Zeroizing::default();
                        self.desk.sync.done = true;
                        return self.reset_profile_scroll();
                    }
                    Err(e) => self.desk.error = Some(e.into()),
                }
            }
            Chosen(id, outcome) if id == ticket && s.busy => {
                s.busy = false;
                match outcome {
                    Ok(Some(folder)) => s.folder = folder,
                    Ok(None) => {}
                    Err(_) => self.desk.error = Some(IO.into()),
                }
            }
            Chosen(..) | Prepared(..) | Published(..) => {}
            other => {
                self.desk.error = None;
                s.id = s.id.wrapping_add(1);
                let id = s.id;
                s.done = false;
                if !matches!(other, Apply) {
                    s.plan = None
                }
                match other {
                    Pick => {
                        s.busy = true;
                        return Task::perform(
                            async {
                                tokio::task::spawn_blocking(|| {
                                    crate::sharing::select("Carpeta de sincronización")
                                })
                                .await
                                .unwrap_or(Err(IO))
                            },
                            move |r| Message::Sync(Chosen(id, r)),
                        );
                    }
                    Folder(v) => s.folder = v,
                    Phrase(v) => s.pass = v,
                    PreferFile(v) => s.prefer_file = v,
                    Compare => {
                        let folder = s.folder.clone();
                        let pass = s.pass.clone();
                        let prefer = s.prefer_file;
                        let snapshot = Catalog::from_app(self);
                        self.desk.sync.busy = true;
                        return Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    Plan::prepare(snapshot?, folder, pass, prefer).map(Arc::new)
                                })
                                .await
                                .unwrap_or(Err(IO))
                            },
                            move |p| Message::Sync(Prepared(id, p)),
                        );
                    }
                    Apply => {
                        let Some(plan) = s.plan.clone() else {
                            return Task::none();
                        };
                        if let Err(e) = plan.current(self) {
                            self.desk.error = Some(e.into());
                            self.desk.sync.plan = None;
                            return Task::none();
                        }
                        self.desk.sync.busy = true;
                        return Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || plan.publish())
                                    .await
                                    .unwrap_or(Err(IO))
                            },
                            move |p| Message::Sync(Published(id, p)),
                        );
                    }
                    _ => unreachable!(),
                }
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::{Method, Route};
    const KEY: &str = "sync-fixture-only-42";
    fn profile(label: &str) -> Profile {
        Profile {
            name: label.to_owned(),
            server: format!("{label}.internal"),
            username: "test".into(),
            ..Default::default()
        }
    }
    fn client() -> App {
        let (mut a, _) = App::boot();
        let mut saved = profile("design");
        saved.credential_id = Some("0".repeat(32));
        saved.microphone = true;
        saved.sharing.printers = true;
        saved.sharing.drive = Some("private-folder".into());
        saved.last_used = 193;
        saved.route = Route {
            method: Method::Ssh,
            via: "jump".into(),
            review: false,
        };
        a.saved = vec![saved];
        a
    }
    #[test]
    fn sync_two_catalogs_authentication_conflicts_and_stale_previews() {
        let root = tempfile::tempdir().unwrap();
        let first = client();
        let prepare = |a: &App, pass: &str, prefer| {
            Plan::prepare(
                Catalog::from_app(a).unwrap(),
                root.path().display().to_string(),
                Zeroizing::new(pass.to_owned()),
                prefer,
            )
        };
        let new = prepare(&first, KEY, false).unwrap();
        assert!(new.creating());
        assert!(!new.path.exists());
        new.publish().unwrap();
        let raw = std::fs::read(&new.path).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("design.internal"));
        let mut encoded = raw.clone();
        let clear = String::from_utf8(envelope::open(KEY, &mut encoded).unwrap().to_vec()).unwrap();
        assert!(clear.contains("design.internal"));
        assert!(!clear.contains("private-folder") && !clear.contains("credential_id"));
        assert_eq!(
            prepare(&first, "incorrect phrase", false).err(),
            Some(INVALID)
        );
        assert_eq!(prepare(&first, "", false).err(), Some(SHORT));
        let mut tampered = raw.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert_eq!(envelope::open(KEY, &mut tampered).err(), Some(INVALID));
        let mut second = client();
        second.saved = vec![profile("lab")];
        let mut merged = prepare(&second, KEY, false).unwrap();
        assert_eq!(merged.added, 1);
        assert_eq!(merged.counts().0, 2);
        merged.merged.restore_local(&second.saved);
        let imported = &merged.merged.profiles[1];
        assert!(
            imported.credential_id.is_none() && !imported.microphone && imported.sharing.empty()
        );
        assert!(imported.route.review && imported.last_used == 0);
        merged.publish().unwrap();
        assert_eq!(new.publish(), Err(CHANGED));
        second.saved[0].favorite = true;
        assert_eq!(merged.current(&second), Err(CHANGED));
        let preferred = prepare(&second, KEY, true).unwrap();
        let local = prepare(&second, KEY, false).unwrap();
        assert_eq!(preferred.conflicts, 1);
        assert!(!preferred.merged.profiles[0].favorite);
        assert!(local.merged.profiles[0].favorite);
        let mut back = prepare(&first, KEY, false).unwrap();
        back.merged.restore_local(&first.saved);
        let old = &back.merged.profiles[0];
        assert!(old.microphone && old.sharing.printers && !old.route.review);
        assert_eq!(old.credential_id, first.saved[0].credential_id);
        assert_eq!(back.merged.profiles[1].name, "lab");
        let next = prepare(&first, KEY, false).unwrap();
        assert_ne!(back.sealed, next.sealed);
    }
    #[test]
    fn cancel_drops_phrase_and_ignores_late_picker() {
        let mut a = client();
        let _ = a.work(crate::Action::Show(Dialog::Sync));
        let _ = a.synchronize(Action::Phrase(Zeroizing::new(KEY.into())));
        let stale = a.desk.sync.id;
        let _ = a.work(crate::Action::Cancel);
        let _ = a.work(crate::Action::Show(Dialog::Sync));
        let _ = a.synchronize(Action::Chosen(stale, Ok(Some("wrong".into()))));
        assert!(a.desk.sync.pass.is_empty() && a.desk.sync.folder.is_empty());
    }
    #[test]
    fn local_write_fails_before_modifying_prior_files_if_staging_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let first = tmp.path().join("local");
        std::fs::write(&first, b"old").unwrap();
        let bad = first.join("not-a-folder");
        assert!(
            commit_local(&[(first.clone(), b"new".to_vec()), (bad, b"other".to_vec())]).is_err()
        );
        assert_eq!(std::fs::read(first).unwrap(), b"old");
    }
}
