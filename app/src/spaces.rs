//! Named, local mosaics. A layout can only launch profiles still in the catalog.
//! Never serialize a Profile, a vault reference or a password into a space.
use crate::{App, Engine, Job, Layout, Profile, Task, mosaic::Shape, profiles, workspace::Dialog};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Member {
    name: String,
    folder: String,
    endpoint: String,
    #[serde(default, skip_serializing_if = "crate::access::Route::direct")]
    route: crate::access::Route,
    username: String,
    nla: bool,
    engine: Engine,
}
impl Member {
    pub fn placeholder(&self) -> Profile {
        Profile {
            name: self.name.clone(),
            folder: self.folder.clone(),
            server: self.endpoint.clone(),
            route: self.route.clone(),
            username: self.username.clone(),
            engine: self.engine,
            nla: self.nla,
            ..Default::default()
        }
    }
    pub fn from_profile(p: &Profile) -> Option<Self> {
        Some(Self {
            name: p.name.clone(),
            folder: p.folder.clone(),
            endpoint: p.endpoint()?,
            route: p.route.clone(),
            username: p.username.trim().to_owned(),
            nla: p.nla,
            engine: p.engine,
        })
    }
    fn same_target(&self, p: &Profile) -> bool {
        p.endpoint().as_ref() == Some(&self.endpoint)
            && self.route.method == p.route.method
            && self.route.via == p.route.via
            && p.username.trim() == self.username
            && p.engine == self.engine
            && p.nla == self.nla
    }
    pub fn resolve(&self, profiles: &[Profile]) -> Option<usize> {
        // A renamed profile can still be used when the target is unambiguous.
        let mut candidates = profiles
            .iter()
            .enumerate()
            .filter(|(_, p)| self.same_target(p));
        let mut exact = candidates
            .clone()
            .filter(|(_, p)| self.name == p.name && self.folder == p.folder);
        if let Some((i, _)) = exact.next() {
            return exact.next().is_none().then_some(i);
        }
        let (i, _) = candidates.next()?;
        candidates.next().is_none().then_some(i)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Saved {
    pub name: String,
    entries: Vec<Member>,
    pub focus: usize,
    preset: Layout,
    pub shape: Shape,
}
impl Saved {
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub(crate) fn valid(&self) -> bool {
        valid_name(&self.name)
            && self.preset != Layout::Single
            && self.focus < self.len()
            && self.shape.valid(self.len())
    }
}
fn valid_name(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= 48 && !s.contains(char::is_control)
}

#[derive(Default)]
pub struct Book {
    pub items: Vec<Saved>,
    pub unreadable: bool,
}
impl Book {
    pub fn load() -> Self {
        let Some(path) = profiles::file().map(|p| p.with_file_name("espacios.json")) else {
            return Self::default();
        };
        if !path.exists() {
            return Self::default();
        }
        let list = std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<Saved>>(&b).ok());
        match list {
            Some(items) if items.iter().all(Saved::valid) => Self {
                items,
                unreadable: false,
            },
            _ => Self {
                items: vec![],
                unreadable: true,
            },
        }
    }
    fn store(&mut self, items: Vec<Saved>) -> Result<(), &'static str> {
        if self.unreadable {
            return Err("No se pudieron leer los espacios de trabajo.");
        }
        let error = "No se pudo guardar el espacio de trabajo.";
        let path = profiles::file()
            .ok_or(error)?
            .with_file_name("espacios.json");
        profiles::write_json(&path, &items).map_err(|_| error)?;
        self.items = items;
        Ok(())
    }
}

impl App {
    pub fn needs_profiles(&self) -> bool {
        self.tabs
            .iter()
            .filter(|t| self.desk.mosaic.ids.contains(&t.id))
            .any(|t| {
                Member::from_profile(&t.profile)
                    .and_then(|m| m.resolve(&self.saved))
                    .is_none()
            })
    }
    pub fn space_snapshot(&self, name: String) -> Result<Saved, &'static str> {
        self.snapshot_from(name, &self.saved)
    }
    fn snapshot_from(&self, name: String, profiles: &[Profile]) -> Result<Saved, &'static str> {
        let grid = &self.desk.mosaic;
        let shape = grid
            .snapshot()
            .ok_or("Abre las conexiones que quieras guardar.")?;
        let entries = grid
            .ids
            .iter()
            .map(|id| {
                let p = &self.tabs.iter().find(|t| t.id == *id)?.profile;
                let member = Member::from_profile(p)?;
                let i = member.resolve(profiles)?;
                Member::from_profile(&profiles[i])
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("Guarda primero cada conexión como perfil y vuelve al mosaico.")?;
        let focus = grid.ids.iter().position(|v| *v == self.active).unwrap_or(0);
        Ok(Saved {
            name,
            entries,
            focus,
            preset: grid.preset,
            shape,
        })
    }
    pub fn save_tile_positions(&mut self) -> Job {
        let grid = &self.desk.mosaic;
        let Some(name) = &grid.space else {
            return Task::none();
        };
        let mut items = self.desk.spaces.items.clone();
        let Some(saved) = items.iter_mut().find(|s| &s.name == name) else {
            return Task::none();
        };

        // A closed or detached session must never disappear from a saved
        // workspace as a side effect of dragging two remaining panes.
        let same_members = saved.len() == grid.ids.len()
            && saved.entries.iter().zip(&grid.ids).all(|(member, id)| {
                self.tabs
                    .iter()
                    .find(|tab| tab.id == *id)
                    .is_some_and(|tab| member.same_target(&tab.profile))
            });
        if !same_members {
            let job = self.work(crate::Action::Show(Dialog::SaveSpace));
            self.desk.space_name.clear();
            self.desk.error = Some("Las conexiones cambiaron. Guarda la distribución con otro nombre o actualiza el espacio original.".into());
            return job;
        }

        // Keep the saved startup focus and profile references intact.
        if let Some(shape) = grid.snapshot() {
            saved.shape = shape;
            saved.preset = grid.preset;
            if let Err(error) = self.desk.spaces.store(items) {
                let job = self.work(crate::Action::Show(Dialog::SaveSpace));
                self.desk.error = Some(error.into());
                return job;
            }
        }
        Task::none()
    }
    fn change_space(&mut self, remove: Option<usize>) -> Result<(), &'static str> {
        let mut list = self.desk.spaces.items.clone();
        let current = &self.desk.mosaic.space;
        let mut catalog = None;
        let next = if let Some(i) = remove {
            if i >= list.len() {
                return Err("El espacio ya no existe.");
            }
            let removed = list.remove(i);
            current.clone().filter(|v| v != &removed.name)
        } else {
            let name = self.desk.space_name.trim().to_owned();
            if !valid_name(&name) {
                return Err("Escribe un nombre de hasta 48 caracteres.");
            }
            let snapshot = if self.desk.include_profiles && self.needs_profiles() {
                let mut profiles = self.saved.clone();
                for tab in self
                    .tabs
                    .iter()
                    .filter(|t| self.desk.mosaic.ids.contains(&t.id))
                {
                    let Some(member) = Member::from_profile(&tab.profile) else {
                        return Err("Destino inválido.");
                    };
                    if member.resolve(&profiles).is_none() {
                        let mut p = tab.profile.clone();
                        // Adding a profile here never creates a password or a device grant.
                        p.credential_id = None;
                        p.microphone = false;
                        p.sharing = Default::default();
                        profiles.push(p);
                    }
                }
                let saved = self.snapshot_from(name.clone(), &profiles)?;
                catalog = Some(profiles);
                saved
            } else {
                self.space_snapshot(name.clone())?
            };
            if let Some(i) = list
                .iter()
                .position(|s| s.name.to_lowercase() == name.to_lowercase())
            {
                if current.as_ref() != Some(&list[i].name) {
                    return Err("Ese nombre ya pertenece a otro espacio.");
                }
                list[i] = snapshot;
            } else {
                list.push(snapshot);
            }
            Some(name)
        };
        if self.desk.spaces.unreadable {
            return Err("No se pudieron leer los espacios de trabajo.");
        }
        if let Some(profiles) = catalog
            && !self.save(profiles)
        {
            return Err("No se pudo guardar el catálogo de perfiles.");
        }
        self.desk.spaces.store(list)?;
        self.desk.mosaic.space = next;
        Ok(())
    }
    pub fn submit_space(&mut self, remove: Option<usize>) {
        match self.change_space(remove) {
            Ok(()) => {
                self.desk.dialog = None;
                self.desk.error = None;
                self.schedule();
            }
            Err(e) => self.desk.error = Some(e.into()),
        }
    }
    pub fn open_space(&mut self, index: usize) -> Job {
        if self.detached || self.account_busy {
            return Task::none();
        }
        let Some(saved) = self
            .desk
            .spaces
            .items
            .get(index)
            .cloned()
            .filter(Saved::valid)
        else {
            return Task::none();
        };
        // Resolve every reference before moving windows or opening sockets.
        let Some(indices) = saved
            .entries
            .iter()
            .map(|m| m.resolve(&self.saved))
            .collect::<Option<Vec<_>>>()
        else {
            self.release();
            self.leave_editor();
            self.desk.dialog = Some(Dialog::MissingSpace(index));
            return Task::none();
        };
        self.release();
        self.leave_editor();
        self.panel = false;
        let mut jobs = Vec::new();
        let mut ids = Vec::new();
        let mut launch = Vec::new();
        let mut stale = Vec::new();
        for i in indices {
            let p = &self.saved[i];
            let matches = |t: &&crate::Tab| {
                t.profile.name == p.name
                    && t.profile.folder == p.folder
                    && t.profile.target() == p.target()
                    && t.profile.username == p.username
                    && t.profile.nla == p.nla
                    && t.profile.engine == p.engine
                    && !ids.contains(&t.id)
            };
            let existing = self
                .all_tabs()
                .filter(matches)
                .min_by_key(|t| t.error.is_some())
                .map(|t| (t.id, t.error.is_some()));
            if let Some((id, false)) = existing {
                if let Some((&window, _)) = self.windows.iter().find(|(_, w)| w.active == id) {
                    jobs.push(self.rejoin(window));
                }
                ids.push(id);
            } else {
                if let Some((id, true)) = existing {
                    stale.push(id);
                }
                let id = self.next;
                self.next += 1;
                ids.push(id);
                launch.push((id, i));
            }
        }
        for id in stale {
            self.dismiss(id);
        }
        let multiple = saved.len() > 1;
        let focus = ids[saved.focus];
        self.desk.layout = saved.preset;
        self.desk
            .mosaic
            .install(ids, &saved.shape, saved.preset, Some(saved.name));
        let regions = self.mosaic_regions();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        for &(id, i) in &launch {
            let p = self.saved[i].clone();
            let target = if multiple && p.display_mode(self.prefs.mode) == crate::Mode::Adaptive {
                self.region_target(regions[&id])
            } else {
                self.target()
            };
            self.add_session(id, p, None, None, target);
            self.saved[i].last_used = stamp;
        }
        if !launch.is_empty() && !self.unreadable && profiles::save(&self.saved).is_err() {
            self.feedback = Some(("No se pudo guardar el catálogo de perfiles.".into(), true));
        }
        self.select(focus);
        if self.full {
            jobs.push(self.fullscreen());
        }
        Task::batch(jobs)
    }
}
