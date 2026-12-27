//! Session-local display changes. Only the root window owns the profile catalog.
use super::{Choice, Mode, Resolution};
use crate::{App, Input, Job, Profile, Tab};
use iced::{Task, widget::operation, window};
use std::time::Instant;

#[derive(Clone)]
pub enum Action {
    Open,
    Close,
    Select(Choice),
    Freeze,
    Dimension(usize, String),
    Scale(Mode),
    Remember(bool),
    Apply,
}

pub struct Editor {
    id: u64,
    pub choice: Choice,
    pub dimensions: [String; 2],
    pub scale: Mode,
    pub remember: bool,
    pub applied: bool,
    pub error: Option<&'static str>,
}

impl Editor {
    fn new(tab: &Tab) -> Self {
        let (w, h) = tab
            .profile
            .resolution
            .map_or((tab.size[0] as u16, tab.size[1] as u16), |r| {
                (r.width, r.height)
            });
        let choice = if tab.mode == Mode::Adaptive {
            Choice::Adaptive
        } else if Choice::PRESETS.contains(&Choice::Fixed(w, h)) {
            Choice::Fixed(w, h)
        } else {
            Choice::Custom
        };
        Self {
            id: tab.id,
            choice,
            dimensions: [w.to_string(), h.to_string()],
            scale: if tab.mode == Mode::Adaptive {
                Mode::Fit
            } else {
                tab.mode
            },
            remember: false,
            applied: false,
            error: None,
        }
    }

    fn resolution(&self) -> Result<Option<Resolution>, &'static str> {
        let (w, h) = match self.choice {
            Choice::Default | Choice::Adaptive => return Ok(None),
            Choice::Fixed(w, h) => (w, h),
            Choice::Custom => (
                self.dimensions[0].parse().unwrap_or(0),
                self.dimensions[1].parse().unwrap_or(0),
            ),
        };
        Ok(Some(Resolution::new(w, h, false)?.scaled(self.scale)))
    }
}

impl Tab {
    // Keep the same link, session, clipboard and input channels. DISP is
    // unnecessary when the user just pins the current image or changes scaling.
    pub fn set_display(&mut self, fixed: Option<Resolution>) {
        let target = fixed.map(|r| (r.width, r.height));
        {
            let mut frame = self.link.frame.lock().unwrap_or_else(|e| e.into_inner());
            frame.fixed_size = target;
            frame.all_screens = false;
        }
        self.profile.all_screens = false;
        self.profile.resolution = fixed;
        self.profile.force_adaptive = fixed.is_none();
        self.mode = fixed.map_or(Mode::Adaptive, Resolution::mode);
        self.fallback = false;
        let pending = self.resizing.take().is_some() && target != Some(self.requested);
        self.requested = target.unwrap_or_default();
        if let Some((w, h)) = target
            && (self.size != [u32::from(w), u32::from(h)] || pending)
        {
            self.link.send(Input::Resize(w, h));
            self.resizing = Some(Instant::now());
        }
    }
}

impl App {
    pub fn screen_action(&mut self, action: Action) -> Job {
        match action {
            Action::Open => {
                if let Some(tab) = self.active().filter(|t| t.live()) {
                    let editor = Editor::new(tab);
                    self.release();
                    self.leave_editor();
                    self.settings = false;
                    self.desk.screen = Some(editor);
                }
            }
            Action::Close => self.desk.screen = None,
            Action::Apply => return self.apply_screen(None),
            action => {
                let size = self.active().map(|t| t.size);
                let Some(edit) = &mut self.desk.screen else {
                    return Task::none();
                };
                edit.applied = false;
                edit.error = None;
                match action {
                    Action::Select(choice) => {
                        edit.choice = choice;
                        if let Choice::Fixed(w, h) = choice {
                            edit.dimensions = [w.to_string(), h.to_string()];
                        } else if choice == Choice::Custom {
                            return operation::focus("screen-width");
                        }
                    }
                    Action::Freeze => {
                        if let Some([w, h]) = size {
                            edit.dimensions = [w.to_string(), h.to_string()];
                            let fixed = Choice::Fixed(w as u16, h as u16);
                            edit.choice = if Choice::PRESETS.contains(&fixed) {
                                fixed
                            } else {
                                Choice::Custom
                            };
                        }
                    }
                    Action::Dimension(i, text)
                        if text.len() <= 4 && text.bytes().all(|b| b.is_ascii_digit()) =>
                    {
                        if let Some(dim) = edit.dimensions.get_mut(i) {
                            *dim = text;
                        }
                    }
                    Action::Scale(mode) => edit.scale = mode,
                    Action::Remember(value) => edit.remember = value,
                    _ => {}
                }
            }
        }
        Task::none()
    }

    fn save_display(
        &mut self,
        mut profile: Profile,
        fixed: Option<Resolution>,
    ) -> Result<(), &'static str> {
        if self.unreadable || self.account_busy || profile.endpoint().is_none() {
            return Err("No se puede modificar el catálogo de perfiles.");
        }
        let mut list = self.saved.clone();
        let mut candidates = list.iter_mut().filter(|p| {
            p.name == profile.name
                && p.folder == profile.folder
                && p.engine == profile.engine
                && p.target() == profile.target()
                && p.nla == profile.nla
                && p.username.trim() == profile.username.trim()
        });
        if let Some(p) = candidates.next() {
            if candidates.next().is_some() {
                return Err("Hay varios perfiles iguales. Edita el perfil que quieras guardar.");
            }
            p.follow_folder = false;
            p.all_screens = false;
            p.resolution = fixed;
            p.force_adaptive = fixed.is_none();
        } else {
            // A quick connection can become a profile without copying secrets
            // or granting future microphone access.
            profile.credential_id = None;
            profile.follow_folder = false;
            profile.microphone = false;
            profile.sharing = Default::default();
            profile.all_screens = false;
            profile.resolution = fixed;
            profile.force_adaptive = fixed.is_none();
            if profile.name.is_empty() {
                profile.name.clone_from(&profile.server);
            }
            list.push(profile);
        }
        if !self.save(list) {
            return Err("No se pudo guardar el catálogo de perfiles.");
        }
        Ok(())
    }

    pub fn apply_screen(&mut self, child: Option<window::Id>) -> Job {
        let view = match child {
            Some(id) => {
                let Some(view) = self.windows.get(&id) else {
                    return Task::none();
                };
                view
            }
            None => &*self,
        };
        let Some(editor) = &view.desk.screen else {
            return Task::none();
        };
        let Some(tab) = view.active().filter(|t| t.id == editor.id && t.live()) else {
            return Task::none();
        };
        let result = editor.resolution();
        let save = editor.remember.then(|| tab.profile.clone());
        let result = result.and_then(|fixed| {
            if let Some(p) = save {
                self.save_display(p, fixed)?;
            }
            Ok(fixed)
        });

        let view = match child {
            Some(id) => self.windows.get_mut(&id).unwrap(),
            None => self,
        };
        let editor = view.desk.screen.as_mut().unwrap();
        editor.error = result.as_ref().err().copied();
        editor.applied = result.is_ok();
        if let Ok(fixed) = result {
            view.current().unwrap().set_display(fixed);
            view.schedule();
        }
        Task::none()
    }
}
