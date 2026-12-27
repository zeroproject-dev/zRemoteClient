//! Coordinate the catalog and OS vault without blocking the Iced event loop.
use super::*;
use vault::{Secret, key};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    Save,
    Connect,
    Forget,
}

pub type Outcome = Result<Box<Completed>, &'static str>;
#[derive(Clone)]
pub struct Completed {
    intent: Intent,
    profile: Profile,
    index: Option<usize>,
    saved: Option<Vec<Profile>>,
    secret: Secret,
    warning: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Source {
    Choose,
    Saved {
        index: usize,
        label: String,
        id: String,
        target: String,
    },
}
impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Choose => f.write_str(tr("Elegir perfil de origen")),
            Self::Saved { label, .. } => f.write_str(&ui::short(label, 30)),
        }
    }
}
impl Source {
    fn candidate(index: usize, src: &Profile, dst: &Profile) -> Option<Self> {
        if dst.username.trim().is_empty()
            || dst.username.trim() != src.username.trim()
            || dst.nla != src.nla
        {
            return None;
        }
        Some(Self::Saved {
            index,
            label: format!("{} · {}", src.name, src.server),
            id: key(src)?,
            target: dst.target()?,
        })
    }
    fn read(&self, catalog: &[Profile], destination: &Profile) -> vault::Result<Secret> {
        let Self::Saved { index, id, .. } = self else {
            return Err("Elige un perfil de origen.");
        };
        if catalog
            .get(*index)
            .and_then(|p| Self::candidate(*index, p, destination))
            .as_ref()
            != Some(self)
        {
            return Err("Los perfiles cambiaron. Vuelve a elegir la contraseña.");
        }
        let value = vault::read(id)?;
        if value.is_empty() {
            return Err("La contraseña guardada está vacía.");
        }
        Ok(value)
    }
}
impl App {
    pub fn saved_sources(&self) -> Vec<Source> {
        self.saved
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != self.editing)
            .filter_map(|(i, source)| Source::candidate(i, source, &self.form))
            .collect()
    }
    pub fn choose_source(&mut self, source: Option<Source>) {
        if self.account_busy || !self.form_open {
            return;
        }
        if source.is_none() {
            self.reset_account();
            return;
        }
        if self.reuse.is_none() {
            self.remember_password = false
        }
        self.reuse = source;
        self.secret = Secret::default();
        self.feedback = None;
    }
}
struct Request {
    reuse: Option<Source>,
    intent: Intent,
    profile: Profile,
    index: Option<usize>,
    saved: Vec<Profile>,
    secret: Secret,
    remember: bool,
    readonly: bool,
}

fn same_account(a: &Profile, b: &Profile) -> bool {
    a.target() == b.target() && a.username.trim() == b.username.trim() && a.nla == b.nla
}

impl Request {
    fn run(mut self, save: impl FnOnce(&[Profile]) -> anyhow::Result<()>) -> Outcome {
        if self.intent != Intent::Forget {
            if self.intent == Intent::Save {
                self.profile.route.review = false;
            }
            self.profile.route.validate(&self.profile)?;
            if self.profile.all_screens {
                crate::monitors::Layout::local()?;
                if self.profile.engine != crate::Engine::FreeRDP {
                    return Err("Usar varias pantallas requiere FreeRDP.");
                }
            }
            self.profile.sharing.validate(self.profile.engine)?;
        }
        if let Some(source) = self.reuse.take()
            && self.intent != Intent::Forget
        {
            self.secret = source.read(&self.saved, &self.profile)?;
        }
        let p = &mut self.profile;
        let old = self.index.and_then(|i| self.saved.get(i));
        let old_key = old.and_then(key);
        let connect = self.intent == Intent::Connect;
        let write = self.intent != Intent::Forget && self.remember && !self.secret.is_empty();
        let persist = !connect || write;
        if persist && self.readonly {
            return Err("No se puede modificar el catálogo de perfiles.");
        }
        if self.intent == Intent::Forget {
            vault::delete(
                old_key
                    .as_deref()
                    .ok_or("Este perfil no tiene contraseña guardada.")?,
            )?;
            p.credential_id = None;
        } else if write {
            // Use a fresh entry, so a failed catalog write cannot replace a working password.
            p.credential_id = Some(vault::new_id()?);
            vault::store(&key(p).ok_or("Destino inválido.")?, &self.secret)?;
        } else if connect && self.remember {
            self.secret = vault::read(&key(p).ok_or("Escribe la contraseña antes de conectar.")?)?;
            if self.secret.is_empty() {
                return Err("La contraseña guardada está vacía.");
            }
        }
        if self.secret.contains('\0') {
            return Err("La contraseña contiene caracteres no admitidos.");
        }

        let mut warning = false;
        let mut changed = false;
        if persist {
            let i = *self.index.get_or_insert(self.saved.len());
            if i == self.saved.len() {
                self.saved.push(p.clone());
            } else {
                self.saved[i] = p.clone();
            }
            changed = true;
        }
        if connect
            && let Some(i) = self.index
            && !self.readonly
        {
            if self.saved[i].engine == p.engine {
                self.saved[i].clipboard = p.clipboard;
                if same_account(&self.saved[i], p) {
                    self.saved[i].audio = p.audio;
                    self.saved[i].limits = p.limits;
                    if self.saved[i].folder == p.folder {
                        self.saved[i].follow_folder = p.follow_folder;
                    }
                    self.saved[i].resolution = p.resolution;
                    self.saved[i].all_screens = p.all_screens;
                    self.saved[i].force_adaptive = p.force_adaptive;
                    self.saved[i].microphone = p.microphone;
                }
            }
            self.saved[i].last_used = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            changed = true;
        }
        if changed && save(&self.saved).is_err() {
            if write && let Some(k) = key(p) {
                let _ = vault::delete(&k);
            }
            if persist {
                return Err(if self.intent == Intent::Forget {
                    "Contraseña eliminada. No se pudo actualizar el catálogo."
                } else {
                    "No se pudo guardar el catálogo de perfiles."
                });
            }
            changed = false;
        }
        if persist
            && self.intent != Intent::Forget
            && let Some(k) = old_key
            && !self
                .saved
                .iter()
                .any(|other| key(other).as_ref() == Some(&k))
        {
            warning = vault::delete(&k).is_err();
        }
        if !connect {
            self.secret = Secret::default();
        }
        Ok(Box::new(Completed {
            profile: self.profile,
            intent: self.intent,
            secret: self.secret,
            index: self.index,
            saved: changed.then_some(self.saved),
            warning,
        }))
    }
}

impl App {
    // Only an explicit connect action may use a stored password. Editing,
    // importing and retrying after a failure must keep the normal form.
    pub fn connect_saved(&mut self, index: usize) -> Job {
        let Some(p) = self.saved.get(index) else {
            return Task::none();
        };
        if let Some(tab) = self.matching_tab(p).filter(|t| t.error.is_none()) {
            return self.update(Message::Select(tab.id));
        }
        let focus = self.open_form(p.clone(), Some(index));
        if !self.remember_password || self.form.username.trim().is_empty() {
            return focus;
        }
        // Reuse validation, vault lookup and last-used tracking. The form is
        // only visible if validation fails or the vault cannot return the secret.
        let job = self.submit_account(Intent::Connect);
        self.form_open = !self.account_busy;
        job
    }

    pub fn change_account(&mut self, mode_only: bool) {
        self.form.sharing = Default::default();
        // Only a manually typed password can survive switching between NLA and TLS.
        let manual = mode_only.then(|| std::mem::take(&mut self.secret));
        let opted_in = self.form.credential_id.is_none() && self.remember_password;
        self.reset_account();
        if self.editing.is_none() && opted_in {
            self.remember_password = true;
        }
        if let Some(secret) = manual {
            self.secret = secret;
            if !self.secret.is_empty() && self.form.credential_id.is_some() {
                self.remember_password = false;
            }
        }
    }
    pub fn reset_account(&mut self) {
        self.desk.pick_folder = self.desk.pick_folder.wrapping_add(1);
        self.reuse = None;
        self.secret = Secret::default();
        self.form.credential_id = self
            .editing
            .and_then(|i| self.saved.get(i))
            .filter(|saved| same_account(saved, &self.form))
            .and_then(|saved| saved.credential_id.clone());
        self.remember_password = key(&self.form).is_some();
        self.feedback = None;
    }

    pub fn submit_account(&mut self, intent: Intent) -> Job {
        if !self.form_open || self.account_busy {
            return Task::none();
        }
        let profile = match self.validate() {
            Ok(p) => p,
            Err(e) => {
                self.feedback = Some((e.to_string(), true));
                return Task::none();
            }
        };
        let mut index = self.editing.filter(|&i| i < self.saved.len());
        if intent == Intent::Connect {
            index = index.filter(|&i| same_account(&self.saved[i], &profile));
        }
        let known = (key(&profile).is_some() && self.remember_password)
            || matches!(self.reuse, Some(Source::Saved { .. }));
        if intent != Intent::Forget {
            let invalid = if matches!(self.reuse, Some(Source::Choose)) {
                Some("Elige un perfil de origen.")
            } else if self.reuse.is_some() && intent == Intent::Save && !self.remember_password {
                Some("Activa Guardar una copia para conservar esta contraseña.")
            } else if self.secret.contains('\0') || profile.username.contains('\0') {
                Some("El usuario o la contraseña contienen caracteres no admitidos.")
            } else if self.remember_password
                && (profile.username.is_empty() || (!known && self.secret.is_empty()))
            {
                Some("Indica usuario y contraseña para guardarlos en este equipo.")
            } else if intent == Intent::Connect
                && profile.nla
                && (profile.username.is_empty() || (self.secret.is_empty() && !known))
            {
                Some("NLA requiere usuario y contraseña.")
            } else {
                None
            };
            if let Some(message) = invalid {
                self.feedback = Some((message.into(), true));
                return Task::none();
            }
        }
        let request = Request {
            reuse: self.reuse.clone(),
            intent,
            profile: if intent == Intent::Forget {
                let Some(i) = index else { return Task::none() };
                self.saved[i].clone()
            } else {
                profile
            },
            index,
            secret: self.secret.clone(),
            saved: self.saved.clone(),
            readonly: self.unreadable,
            remember: self.remember_password,
        };
        self.account_busy = true;
        self.feedback = None;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || request.run(profiles::save))
                    .await
                    .unwrap_or(Err("No se pudo completar la operación."))
            },
            Message::AccountDone,
        )
    }

    pub fn complete_account(&mut self, result: Outcome) -> Job {
        self.account_busy = false;
        let done = match result {
            Ok(done) => *done,
            Err(e) => {
                self.feedback = Some((e.into(), true));
                if !self.form_open {
                    self.form_open = true;
                    return operation::focus("password");
                }
                return Task::none();
            }
        };
        if let Some(list) = done.saved {
            // Apply a saved change to its open profile without reconnecting.
            if let Some(i) = done.index
                && let (Some(old), Some(new)) = (self.saved.get(i), list.get(i))
                && (old.clipboard != new.clipboard
                    || old.audio != new.audio
                    || old.limits != new.limits)
                && same_account(old, new)
            {
                for tab in self
                    .tabs
                    .iter_mut()
                    .chain(self.windows.values_mut().flat_map(|w| w.tabs.iter_mut()))
                {
                    if same_account(&tab.profile, old)
                        && tab.profile.engine == old.engine
                        && tab.profile.name == old.name
                        && tab.profile.folder == old.folder
                    {
                        if old.clipboard != new.clipboard {
                            tab.profile.clipboard = new.clipboard;
                        }
                        if old.limits != new.limits {
                            tab.profile.limits = new.limits;
                        }
                        if old.audio != new.audio {
                            tab.profile.audio = new.audio;
                        }
                    }
                }
            }
            self.saved = list;
        }
        if done.intent == Intent::Connect {
            if self.confirm.is_none() {
                self.spawn(done.profile, done.secret, None);
                self.close_form();
            }
            return Task::none();
        }
        self.editing = done.index;
        if done.intent == Intent::Forget {
            self.reset_account();
            self.feedback = Some(("Contraseña eliminada de este equipo.".into(), false));
            return Task::none();
        }
        self.reuse = None;
        self.form = done.profile;
        let stored = key(&self.form).is_some();
        if self.remember_password && stored {
            self.secret = Secret::default();
        }
        let message = if done.warning {
            "Perfil guardado. No se pudo eliminar la entrada anterior del almacén."
        } else if stored {
            "Perfil guardado. La contraseña está en el almacén del sistema."
        } else {
            "Perfil guardado sin contraseña."
        };
        self.feedback = Some((message.into(), done.warning));
        Task::none()
    }
}

#[cfg(test)]
#[test]
fn save_only_limits_updates_open_profile_and_preserves_unrelated_session() {
    let mut a = App::empty(Preferences::default());
    let _first = crate::routing_tests::add(&mut a, 1);
    let _second = crate::routing_tests::add(&mut a, 2);
    a.tabs[0].profile.server = "guest.local".into();
    a.tabs[1].profile.server = "other.local".into();
    a.saved.push(a.tabs[0].profile.clone());
    let _ = a.open_form(a.saved[0].clone(), Some(0));
    let limits = limits::Limits {
        fps: 24,
        background: 5,
        mbps: 15,
        ..Default::default()
    };
    let _ = a.update(Message::FormLimits(limits));
    let outcome = Request {
        reuse: None,
        intent: Intent::Save,
        profile: a.form.clone(),
        index: Some(0),
        saved: a.saved.clone(),
        secret: Default::default(),
        remember: false,
        readonly: false,
    }
    .run(|_| Ok(()));
    let _ = a.update(Message::AccountDone(outcome));
    assert_eq!(a.saved[0].limits, limits);
    assert_eq!(a.tabs[0].profile.limits, limits);
    assert_eq!(a.tabs[1].profile.limits, Default::default());
    assert_eq!(a.tabs[0].link.frame.lock().unwrap().target_fps(), 5);
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn save_reload_connect_and_forget_in_isolated_catalog() {
        let initial = Profile {
            server: "127.0.0.1:33901".into(),
            username: "test".into(),
            nla: true,
            ..Default::default()
        };
        let mut catalog = String::new();
        let first = Request {
            reuse: None,
            intent: Intent::Save,
            profile: initial,
            index: None,
            saved: Vec::new(),
            secret: Secret::new("test-only-value".into()),
            remember: true,
            readonly: false,
        }
        .run(|list| {
            catalog = serde_json::to_string(list)?;
            Ok(())
        })
        .unwrap();
        let k = key(&first.profile).unwrap();
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = vault::delete(&self.0);
            }
        }
        let _guard = Cleanup(k.clone());
        assert!(!catalog.contains("test-only-value"));
        assert!(first.secret.is_empty());
        let request = |intent| {
            let saved: Vec<Profile> = serde_json::from_str(&catalog).unwrap();
            Request {
                reuse: None,
                intent,
                profile: saved[0].clone(),
                index: Some(0),
                saved,
                secret: Secret::default(),
                remember: true,
                readonly: false,
            }
        };
        let mut reused = request(Intent::Connect);
        reused.profile.server = "127.0.0.1:33902".into();
        reused.profile.credential_id = None;
        reused.index = None;
        let source = Source::candidate(0, &reused.saved[0], &reused.profile).unwrap();
        let mut changed = reused.profile.clone();
        changed.server = "127.0.0.1:33903".into();
        assert!(source.read(&reused.saved, &changed).is_err());
        changed = reused.profile.clone();
        changed.nla = false;
        assert!(Source::candidate(0, &reused.saved[0], &changed).is_none());
        reused.reuse = Some(source.clone());
        reused.remember = false;
        let once = reused.run(|_| anyhow::bail!("unexpected write")).unwrap();
        assert_eq!(once.secret.as_str(), "test-only-value");
        assert!(once.profile.credential_id.is_none());
        let mut copy = request(Intent::Save);
        copy.index = None;
        copy.profile = once.profile.clone();
        copy.reuse = Some(source);
        let copied = copy.run(|_| Ok(())).unwrap();
        let target = key(&copied.profile).unwrap();
        let _copy_guard = Cleanup(target.clone());
        assert_ne!(target, k);
        assert_eq!(vault::read(&target).unwrap().as_str(), "test-only-value");
        let ready = request(Intent::Connect).run(|_| Ok(())).unwrap();
        assert_eq!(ready.secret.as_str(), "test-only-value");
        let mut retry = request(Intent::Save);
        retry.secret = Secret::new("replacement".into());
        assert!(
            retry
                .run(|_| anyhow::bail!("simulated disk error"))
                .is_err()
        );
        assert_eq!(vault::read(&k).unwrap().as_str(), "test-only-value");
        let forgotten = request(Intent::Forget).run(|_| Ok(())).unwrap();
        assert!(key(&forgotten.profile).is_none());
        assert!(vault::read(&k).is_err());
    }
}
