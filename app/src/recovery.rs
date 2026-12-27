//! Persist window geometry and profile references, never session secrets.
use crate::{
    App, HOME, Job, Layout, Task, mosaic::Shape, profiles, session, spaces::Member, tr, windows,
};
use iced::{Point, Size, window};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Tracker {
    normal_launch: bool,
    last_heartbeat: Option<std::time::SystemTime>,
    checked: Option<Instant>,
    last: Option<Snapshot>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Geometry {
    size: [f32; 2],
    at: Option<[f32; 2]>,
    scale: f32,
    maximized: bool,
}
impl Geometry {
    fn capture(app: &App) -> Self {
        Self {
            size: [app.size.width, app.size.height],
            at: app.placement.origin.map(|p| [p.x, p.y]),
            scale: app.scale,
            maximized: if app.full {
                app.restore_zoom
            } else {
                app.maximized
            },
        }
    }
    fn apply(&self, config: &mut window::Settings) {
        let [w, h] = self.size;
        config.size = Size::new(w.clamp(780., 16384.), h.clamp(540., 16384.));
        if let Some([x, y]) = self.at {
            #[cfg(windows)]
            {
                // drop_position works in physical pixels relative to the tab grip.
                let scale = self.scale.clamp(0.5, 8.);
                config.position = windows::drop_position(
                    Point::new((x + 90.) * scale, (y + 20.) * scale),
                    config.size,
                    scale,
                );
            }
            #[cfg(not(windows))]
            {
                config.position = window::Position::Specific(Point::new(x, y));
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Slot {
    id: u64,
    member: Member,
    saved: bool,
    separate: Option<Geometry>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Tiles {
    ids: Vec<u64>,
    shape: Shape,
    preset: Layout,
    space: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    root: Geometry,
    active: u64,
    tiled: bool,
    slots: Vec<Slot>,
    tiles: Option<Tiles>,
}
impl Snapshot {
    fn capture(root: &App) -> Option<Self> {
        let mut slots = Vec::new();
        for view in std::iter::once(root).chain(root.windows.values()) {
            for tab in &view.tabs {
                let member = Member::from_profile(&tab.profile)?;
                slots.push(Slot {
                    id: tab.id,
                    saved: member.resolve(&root.saved).is_some(),
                    member,
                    separate: view.detached.then(|| Geometry::capture(view)),
                });
            }
        }
        slots.sort_by_key(|s| s.id);
        let grid = &root.desk.mosaic;
        let tiles = grid.snapshot().map(|shape| Tiles {
            ids: grid.ids.clone(),
            shape,
            preset: grid.preset,
            space: grid.space.clone(),
        });
        Some(Self {
            root: Geometry::capture(root),
            active: root.active,
            tiled: root.tiled(),
            slots,
            tiles,
        })
    }

    fn valid(&self) -> bool {
        let mut main = std::collections::BTreeSet::new();
        let mut last = HOME;
        for slot in &self.slots {
            if slot.id <= last
                || slot.id >= u64::MAX / 2
                || slot.member.placeholder().endpoint().is_none()
            {
                return false;
            }
            last = slot.id;
            if slot.separate.is_none() {
                main.insert(slot.id);
            }
        }
        if self.active != HOME && !main.contains(&self.active) {
            return false;
        }
        match &self.tiles {
            None => !self.tiled,
            Some(grid) => {
                let ids: std::collections::BTreeSet<_> = grid.ids.iter().copied().collect();
                grid.preset != Layout::Single
                    && ids.len() == grid.ids.len()
                    && ids.is_subset(&main)
                    && grid.shape.valid(ids.len())
                    && (!self.tiled || (ids.len() > 1 && ids.contains(&self.active)))
            }
        }
    }
}

fn path() -> Option<PathBuf> {
    profiles::file().map(|p| p.with_file_name("ultima-sesion.json"))
}
impl App {
    pub fn previous_session(&mut self, config: &mut window::Settings) -> Option<Snapshot> {
        self.recovery.normal_launch =
            std::env::args_os().len() == 1 && !cfg!(test) && !self.unreadable;
        if !self.recovery.normal_launch || !self.prefs.restore_windows {
            return None;
        }
        let file = path().filter(|f| f.exists())?;
        let state = fs::read(file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Snapshot>(&bytes).ok())
            .filter(Snapshot::valid);
        if let Some(s) = &state {
            s.root.apply(config);
            self.recovery.last = state.clone();
        } else {
            self.feedback = Some((tr("No se pudo restaurar la sesión anterior.").into(), true));
            self.recovery.normal_launch = false;
        }
        state
    }

    pub fn toggle_restore(&mut self) {
        self.prefs.restore_windows = !self.prefs.restore_windows;
        self.prefs_error = self.prefs.save().is_err();
        if self.prefs.restore_windows {
            self.checkpoint(true);
        } else {
            self.recovery.last = None;
            if let Some(file) = path().filter(|f| f.exists()) {
                self.prefs_error |= fs::remove_file(file).is_err();
            }
        }
    }

    // Wall time includes sleep even on platforms where Instant stops. A late
    // timer can also mean the process was paused; never tear down a healthy link.
    pub fn heartbeat(&mut self, now: std::time::SystemTime) {
        let Some(previous) = self.recovery.last_heartbeat.replace(now) else {
            return;
        };
        if now.duration_since(previous).unwrap_or_default() < Duration::from_secs(12) {
            return;
        }
        for view in self.windows.values_mut() {
            view.resume_view();
        }
        self.resume_view();
    }

    fn resume_view(&mut self) {
        self.right_alt = false;
        self.placement.drag = None;
        self.desk.mosaic.tile_drag = None;
        self.desk.mosaic.dragging = None;
        for t in self.tabs.iter_mut().filter(|t| t.live()) {
            t.release();
            t.link.traffic.connected();
            t.link
                .frame
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .repaint();
            t.link.send(crate::Input::Refresh);
            if t.mode == crate::Mode::Adaptive && t.resizing.is_some() {
                t.requested = (0, 0);
            }
        }
        self.schedule();
    }

    pub fn checkpoint(&mut self, flush: bool) {
        if !self.recovery.normal_launch
            || !self.prefs.restore_windows
            || self.detached
            || (!flush
                && self
                    .recovery
                    .checked
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(3)))
        {
            return;
        }
        self.recovery.checked = Some(Instant::now());
        let Some(state) = Snapshot::capture(self) else {
            return;
        };
        if self.recovery.last.as_ref() == Some(&state) {
            return;
        }
        if state.valid() && path().is_some_and(|file| profiles::write_json(&file, &state).is_ok()) {
            self.recovery.last = Some(state);
        } else {
            self.feedback = Some((
                tr("No se pudo guardar la distribución de las ventanas.").into(),
                true,
            ));
        }
    }
    pub fn finish_recovery(&mut self) {
        self.checkpoint(true);
        self.recovery.normal_launch = false;
    }

    pub fn restore_session(&mut self, state: Snapshot) -> Job {
        if !state.valid() || !self.tabs.is_empty() || !self.windows.is_empty() {
            return Task::none();
        }
        let mut jobs = Vec::new();
        let mut config = windows::settings();
        state.root.apply(&mut config);
        self.size = config.size;
        if state.root.maximized
            && let Some(id) = self.window
        {
            jobs.push(window::maximize(id, true));
        }
        if let Some(grid) = state.tiles {
            self.desk.layout = if state.tiled {
                grid.preset
            } else {
                Layout::Single
            };
            self.desk
                .mosaic
                .install(grid.ids, &grid.shape, grid.preset, grid.space);
        }
        self.active = state.active;
        let regions = self.mosaic_regions();
        for slot in state.slots {
            self.next = slot.id + 1;
            let profile = slot
                .saved
                .then(|| slot.member.resolve(&self.saved))
                .flatten()
                .map(|i| self.saved[i].clone());
            let view = if let Some(geometry) = slot.separate {
                let mut config = windows::settings();
                geometry.apply(&mut config);
                let mut child = Self::empty(self.prefs.clone());
                child.size = config.size;
                child.detached = true;
                child.focused = false;
                let (id, open) = window::open(config);
                child.window = Some(id);
                child.active = slot.id;
                let task: Job = open.discard();
                jobs.push(if geometry.maximized {
                    task.chain(window::maximize(id, true))
                } else {
                    task
                });
                self.windows.entry(id).or_insert(child)
            } else {
                &mut *self
            };
            let target = if state.tiled
                && let Some(rect) = regions.get(&slot.id)
            {
                view.region_target(*rect)
            } else {
                view.target()
            };
            if let Some(p) = profile {
                view.add_session(slot.id, p, None, None, target);
            } else {
                let (link, _) = session::idle(Default::default());
                view.push_tab(
                    slot.id,
                    slot.member.placeholder(),
                    link,
                    target,
                    Some(tr("Revisa los datos de esta conexión antes de volver a abrirla.").into()),
                );
            }
            if view.detached {
                view.schedule();
            }
        }
        self.schedule();
        Task::batch(jobs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Input, Preferences, Profile, routing_tests::add, workspace::Action};

    #[test]
    fn round_trip_restores_order_detached_geometry_and_focus_without_secrets() {
        let mut app = App::empty(Preferences::default());
        app.window = Some(window::Id::unique());
        app.size = Size::new(1570., 890.);
        let mut inputs = vec![];
        for id in 1..=4 {
            inputs.push(add(&mut app, id));
            app.tabs.last_mut().unwrap().profile = Profile {
                name: format!("Work {id}"),
                server: format!("guest-{id}.invalid"),
                credential_id: Some("vault-do-not-save".into()),
                microphone: true,
                ..Profile::default()
            };
        }
        let _ = app.separate(2, None);
        let child = app.windows.values_mut().next().unwrap();
        child.size = Size::new(876., 612.);
        child.maximized = true;
        app.select(3);
        let _ = app.work(Action::LayoutMode(Layout::Lead));
        let grid = app.desk.mosaic.grid.as_mut().unwrap();
        let split = *grid.layout().splits().next().unwrap();
        grid.resize(split, 0.62);
        let before = app.mosaic_regions();
        let state = Snapshot::capture(&app).unwrap();
        assert!(state.valid());
        let bytes = serde_json::to_string(&state).unwrap();
        assert!(!bytes.contains("vault-do-not-save") && !bytes.contains("microphone"));
        let mut restored = App::empty(Preferences::default());
        restored.window = Some(window::Id::unique());
        let _ = restored.restore_session(serde_json::from_str(&bytes).unwrap());
        assert_eq!(restored.active, 3);
        assert_eq!(restored.next, 5);
        assert_eq!(restored.mosaic_regions(), before);
        assert!(restored.tabs.iter().map(|t| t.id).eq([1, 3, 4]));
        let child = restored.windows.values().next().unwrap();
        assert_eq!(child.active, 2);
        assert_eq!(child.size, Size::new(876., 612.));
        assert!(restored.all_tabs().all(|t| t.error.is_some()
            && !t.profile.microphone
            && t.profile.credential_id.is_none()));
        let mut corrupt = state.clone();
        corrupt.slots[0].id = 2;
        assert!(!corrupt.valid());
        let mut corrupt = state;
        corrupt.tiles.as_mut().unwrap().ids[0] = 2;
        assert!(!corrupt.valid());
    }

    #[test]
    fn wake_releases_pressed_input_and_requests_one_repaint_per_live_tab() {
        let mut app = App::empty(Preferences::default());
        let mut a = add(&mut app, 1);
        let mut b = add(&mut app, 2);
        let _ = app.separate(2, None);
        app.tabs[0].buttons = 0x1000;
        let stamp = std::time::SystemTime::now();
        app.heartbeat(stamp);
        app.heartbeat(stamp + Duration::from_secs(1));
        assert!(a.try_recv().is_err() && b.try_recv().is_err());
        app.heartbeat(stamp + Duration::from_secs(31));
        assert_eq!(a.try_recv(), Ok(Input::Mouse(0x1000, 0, 0)));
        assert_eq!(a.try_recv(), Ok(Input::Refresh));
        assert_eq!(b.try_recv(), Ok(Input::Refresh));
        app.heartbeat(stamp + Duration::from_secs(32));
        assert!(a.try_recv().is_err() && b.try_recv().is_err());
        assert!(app.all_tabs().all(|t| t.live() && t.buttons == 0));
    }
}
