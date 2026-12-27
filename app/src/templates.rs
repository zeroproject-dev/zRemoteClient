//! Copy named connection settings or follow a folder's defaults.
//! Only these presentation and channel settings may be reused.
use crate::{
    App, Job, Profile, Task, audio, display, limits, paste, profiles, session::Engine, tr,
};
use iced::widget::operation;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Options {
    engine: Engine,
    resolution: Option<display::Resolution>,
    force_adaptive: bool,
    #[serde(deserialize_with = "limits::deserialize")]
    limits: limits::Limits,
    audio: audio::Playback,
    clipboard: paste::Direction,
}
impl Options {
    fn from(p: &Profile) -> Self {
        Self {
            engine: p.engine,
            resolution: p.resolution,
            force_adaptive: p.force_adaptive,
            limits: p.limits,
            audio: p.audio,
            clipboard: p.clipboard,
        }
    }
    fn apply(self, p: &mut Profile) {
        p.engine = self.engine;
        if self.engine != Engine::FreeRDP {
            p.sharing = Default::default();
            p.all_screens = false;
        }
        p.resolution = if p.all_screens { None } else { self.resolution };
        p.force_adaptive = self.force_adaptive;
        p.limits = self.limits;
        p.audio = self.audio;
        p.clipboard = self.clipboard;
    }
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Book {
    names: BTreeMap<String, Options>,
    folders: BTreeMap<String, Options>,
    #[serde(skip)]
    pub(crate) broken: bool,
}
impl Book {
    pub fn count(&self) -> usize {
        self.names.len() + self.folders.len()
    }
    pub fn merge(&mut self, other: Self, prefer_file: bool) -> usize {
        let mut conflicts = 0;
        for (dst, src) in [
            (&mut self.names, other.names),
            (&mut self.folders, other.folders),
        ] {
            for (name, options) in src {
                let current = dst.entry(name).or_insert(options);
                if *current != options {
                    conflicts += 1;
                    if prefer_file {
                        *current = options
                    }
                }
            }
        }
        conflicts
    }
    pub fn load() -> Self {
        let Some(path) = profiles::file().map(|p| p.with_file_name("plantillas.json")) else {
            return Self::default();
        };
        match fs::read(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            data => data
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_else(|| Self {
                    broken: true,
                    ..Self::default()
                }),
        }
    }
    fn save(&self) -> bool {
        !self.broken
            && profiles::file().is_some_and(|path| {
                profiles::write_json(&path.with_file_name("plantillas.json"), self).is_ok()
            })
    }
    pub fn resolve(&self, profiles: &mut [Profile]) {
        for p in profiles.iter_mut().filter(|p| p.follow_folder) {
            if let Some(options) = self.folders.get(&p.folder) {
                options.apply(p)
            } else {
                p.follow_folder = false;
            }
        }
    }
    pub fn choices(&self, folder: &str) -> Vec<Choice> {
        let mut items = vec![Choice::Custom];
        if self.folders.contains_key(folder) {
            items.push(Choice::Folder)
        }
        items.extend(self.names.keys().cloned().map(Choice::Named));
        items
    }
    pub fn has_folder(&self, folder: &str) -> bool {
        self.folders.contains_key(folder)
    }
}

#[derive(Default, Clone, PartialEq, Eq, Debug)]
pub enum Choice {
    #[default]
    Custom,
    Folder,
    Named(String),
}
impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Custom => f.write_str(tr("Ajustes propios")),
            Self::Folder => f.write_str(tr("Heredar de la carpeta")),
            Self::Named(name) => write!(f, "{}", crate::ui::short(name, 23)),
        }
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Closed,
    New,
    Delete,
    SetFolder,
    RemoveFolder,
}
#[derive(Default)]
pub struct Editor {
    pub choice: Choice,
    pub mode: Mode,
    pub name: String,
    pub error: Option<&'static str>,
}
#[derive(Clone)]
pub enum Action {
    Select(Choice),
    Edit(Mode),
    Name(String),
    Submit,
}

impl App {
    pub fn reset_template(&mut self) {
        self.form.follow_folder = false;
        self.desk.template = Editor::default();
    }
    fn use_template(&mut self, choice: Choice) {
        let options = match &choice {
            Choice::Custom => {
                self.reset_template();
                return;
            }
            Choice::Folder => self.templates.folders.get(&self.form.folder),
            Choice::Named(name) => self.templates.names.get(name),
        };
        let Some(options) = options else { return };
        options.apply(&mut self.form);
        self.form.follow_folder = choice == Choice::Folder;
        self.desk.custom_size = custom_size(&self.form);
        self.desk.template = Editor {
            choice,
            ..Editor::default()
        };
    }
    pub fn set_form_folder(&mut self, folder: String) {
        let inherit = self.form.follow_folder
            || (self.editing.is_none()
                && self.form.folder.is_empty()
                && self.desk.template.choice == Choice::Custom);
        self.form.folder = folder;
        if inherit && self.templates.has_folder(&self.form.folder) {
            self.use_template(Choice::Folder);
        } else if self.form.follow_folder {
            self.reset_template();
        } else {
            self.desk.template.mode = Mode::Closed;
        }
    }
    pub fn template_action(&mut self, action: Action) -> Job {
        if !self.form_open || self.account_busy {
            return Task::none();
        }
        self.desk.template.error = None;
        match action {
            Action::Select(choice) => self.use_template(choice),
            Action::Name(s) => self.desk.template.name = s,
            Action::Edit(mode) => {
                self.desk.template.mode = mode;
                self.desk.template.name.clear();
                if mode == Mode::New {
                    return operation::focus("template-name");
                }
            }
            Action::Submit => {
                if let Err(msg) = self.write_template() {
                    self.desk.template.error = Some(msg);
                }
            }
        }
        Task::none()
    }
    fn write_template(&mut self) -> Result<(), &'static str> {
        let mut book = self.templates.clone();
        let folder = self.form.folder.clone();
        let choice = match self.desk.template.mode {
            Mode::New => {
                let name = self.desk.template.name.trim().to_string();
                if name.is_empty()
                    || name.chars().count() > 36
                    || name.chars().any(char::is_control)
                    || book
                        .names
                        .keys()
                        .any(|k| k.to_lowercase() == name.to_lowercase())
                {
                    return Err("Elige un nombre único de hasta 36 caracteres.");
                }
                book.names
                    .insert(name.clone(), Options::from(&self.template_profile()?));
                Choice::Named(name)
            }
            Mode::Delete => {
                let Choice::Named(name) = &self.desk.template.choice else {
                    return Ok(());
                };
                book.names.remove(name);
                Choice::Custom
            }
            Mode::SetFolder if !folder.is_empty() => {
                book.folders
                    .insert(folder, Options::from(&self.template_profile()?));
                Choice::Folder
            }
            Mode::RemoveFolder if !folder.is_empty() => {
                book.folders.remove(&folder);
                Choice::Custom
            }
            _ => return Ok(()),
        };
        if !book.save() {
            return Err("No se pudieron guardar las plantillas.");
        }
        self.templates = book;
        self.templates.resolve(&mut self.saved);
        self.use_template(choice);
        Ok(())
    }
}
pub fn custom_size(p: &Profile) -> Option<[String; 2]> {
    p.resolution.and_then(|r| {
        (!display::Choice::PRESETS.contains(&display::Choice::Fixed(r.width, r.height)))
            .then(|| [r.width.to_string(), r.height.to_string()])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn templates_exclude_identity_and_permissions_and_resolve_only_followers() {
        let source = Profile {
            server: "private.example".into(),
            username: "secret name".into(),
            nla: true,
            microphone: true,
            credential_id: Some("credential".into()),
            audio: audio::Playback::Muted,
            limits: limits::Limits::default().apply(limits::Preset::Slow),
            ..Profile::default()
        };
        let mut book = Book::default();
        book.folders.insert("Team".into(), Options::from(&source));
        let json = serde_json::to_string(&book).unwrap();
        for private in [
            "microphone",
            "credential",
            "secret name",
            "private.example",
            "nla",
            "username",
            "server",
        ] {
            assert!(!json.contains(private))
        }
        let book: Book = serde_json::from_str(&json).unwrap();
        let mut entries = [
            Profile {
                folder: "Team".into(),
                follow_folder: true,
                ..Default::default()
            },
            Profile {
                folder: "Team".into(),
                ..Default::default()
            },
        ];
        book.resolve(&mut entries);
        assert_eq!(entries[0].limits.fps, 24);
        assert_eq!(entries[1].limits.fps, 60);
        assert!(entries[0].credential_id.is_none() && !entries[0].microphone && !entries[0].nla);
        assert_eq!(entries[0].audio, audio::Playback::Muted);
        let mut app = App::empty(Default::default());
        app.templates = book;
        let _ = app.open_form(Profile::default(), None);
        app.set_form_folder("Team".into());
        assert!(app.form.follow_folder);
        let _ = app.update(crate::Message::FormAudio(audio::Playback::Always));
        assert!(!app.form.follow_folder);
        assert_eq!(app.form.limits.fps, 24);
    }
}
