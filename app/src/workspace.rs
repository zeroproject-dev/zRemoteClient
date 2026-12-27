//! Presentation state for the native multi-session workspace.
use super::*;
use crate::workspace::Action::*;

pub const RAIL: f32 = 224.;
pub const BAR: f32 = 40.;
pub const EXIT_BUTTON_WIDTH: f32 = 252.;
pub const TILE_GAP: f32 = 8.;
pub const TILE_INSET: f32 = 2.;
pub const TILE_BAR: f32 = 32.;
pub const CONTROL_PANEL: f32 = 360.;
pub const STATUS: f32 = 28.;
pub const CHROME: f32 = BAR * 2. + STATUS;
pub const BREAKPOINT: f32 = 1000.;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Layout {
    #[default]
    Grid,
    Lead,
    Columns,
    Rows,
    Single,
}
impl Layout {
    pub fn columns(self, count: usize) -> usize {
        match self {
            Self::Grid => (count as f32).sqrt().ceil() as usize,
            Self::Columns => count,
            _ => 1,
        }
        .max(1)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Favorites,
    Recent,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Quick,
    Search,
}

#[derive(Default)]
pub struct Export {
    pub format: profiles::Format,
    pub selected: BTreeSet<usize>,
    pub writing: bool,
    pub completed: Option<String>,
}

#[derive(Default)]
pub struct TabMenu {
    pub query: String,
    pub entries: Vec<usize>,
    pub selected: usize,
}

#[derive(Clone, Copy)]
pub enum List {
    Sidebar,
    Catalog,
    Picker,
    Export,
    Preview,
}
#[derive(Default)]
pub struct Workspace {
    pub mosaic: crate::mosaic::Mosaic,
    pub custom_size: Option<[String; 2]>,
    pub template: crate::templates::Editor,
    pub resources: bool,
    pub pick_folder: u64,
    pub screen: Option<crate::display::Editor>,
    pub commands: Option<crate::commands::Menu>,
    pub spaces: crate::spaces::Book,
    pub space_name: String,
    pub include_profiles: bool,
    pub retry_slot: Option<u64>,
    pub offsets: [f32; 5],
    pub layout: Layout,
    pub scope: Scope,
    pub drawer: bool,
    pub folded: BTreeSet<String>,
    pub quick: String,
    pub field: Option<Field>,
    pub tab_menu: Option<TabMenu>,
    pub file_path: String,
    pub export: Export,
    pub sync: crate::sync::Panel,
    picker_id: u64,
    pub picking: bool,
    pub pending: Vec<Profile>,
    pub dialog: Option<Dialog>,
    pub folder: String,
    pub error: Option<String>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    SaveSpace,
    DeleteSpace(usize),
    MissingSpace(usize),
    Import,
    Export,
    Sync,
    Folder,
    CloseAll,
}
#[derive(Clone)]
pub enum Action {
    LayoutMode(Layout),
    ResumeMosaic,
    OpenSpace(usize),
    IncludeProfiles(bool),
    AllPanes,
    Split(iced::widget::pane_grid::ResizeEvent),
    Sidebar,
    FilterBy(Scope),
    Fold(String),
    Focus(Field),
    StopEditing,
    QuickInput(String),
    QuickOpen,
    Controls(u64),
    Browse(usize),
    SetFolder(String),
    FavoriteForm,
    Show(Dialog),
    Cancel,
    Submit,
    Name(String),
    FilePath(String),
    TransferTab(Dialog),
    ExportFormat(profiles::Format),
    ExportOne(usize),
    ExportAll,
    ExportDone(u64, Result<String, String>),
    PickFile,
    Picked(u64, picker::Selection),
}
impl App {
    pub fn sidebar_width(&self) -> f32 {
        if !self.detached && !self.full && self.size.width >= BREAKPOINT && !self.prefs.hide_sidebar
        {
            RAIL
        } else {
            0.
        }
    }
    pub fn tiled(&self) -> bool {
        !self.full
            && self.active != HOME
            && self.desk.mosaic.ids.len() > 1
            && self.desk.layout != Layout::Single
    }
    pub fn local_input(&self) -> bool {
        self.placement.drag.is_some()
            || self.history.panel.is_some()
            || self.desk.commands.is_some()
            || self.desk.screen.is_some()
            || self.form_open
            || self.account_busy
            || self.desk.tab_menu.is_some()
            || self.desk.field.is_some()
            || self.desk.drawer
            || self.desk.dialog.is_some()
    }
    pub fn leave_editor(&mut self) {
        self.history.panel = None;
        self.desk.commands = None;
        self.desk.screen = None;
        self.desk.field = None;
        self.desk.drawer = false;
        self.desk.tab_menu = None;
    }
    pub fn folders(&self) -> BTreeSet<&str> {
        self.saved
            .iter()
            .map(|p| p.folder.as_str())
            .chain(self.prefs.folders.iter().map(String::as_str))
            .filter(|s| !s.is_empty())
            .collect()
    }
    pub fn matching(&self, scope: Scope) -> Vec<usize> {
        self.find_profiles(scope, &self.filter)
    }
    pub fn tab_search(&mut self, query: String) {
        // The tab menu always searches the whole catalog, independent of
        // sidebar filters, folded folders and the current desktop.
        self.desk.offsets[List::Picker as usize] = 0.;
        self.desk.tab_menu = Some(TabMenu {
            entries: self.find_profiles(Scope::All, &query),
            query,
            selected: 0,
        });
    }
    fn find_profiles(&self, scope: Scope, query: &str) -> Vec<usize> {
        let needle = query.trim().to_lowercase();
        let mut matches: Vec<_> = self
            .saved
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let include = match scope {
                    Scope::All => true,
                    Scope::Favorites => p.favorite,
                    Scope::Recent => p.last_used > 0,
                };
                (include
                    && (needle.is_empty()
                        || format!(
                            "{} {} {} {} {}",
                            p.name, p.server, p.folder, p.engine, p.username
                        )
                        .to_lowercase()
                        .contains(&needle)))
                .then_some(i)
            })
            .collect();
        if scope == Scope::Recent {
            matches.sort_by_key(|&i| std::cmp::Reverse(self.saved[i].last_used))
        }
        matches
    }
    pub fn matching_tab(&self, p: &Profile) -> Option<&Tab> {
        self.all_tabs()
            .filter(|t| {
                t.profile.server.eq_ignore_ascii_case(&p.server)
                    && t.profile.route == p.route
                    && t.profile.username == p.username
                    && t.profile.engine == p.engine
                    && t.profile.nla == p.nla
                    && (t.profile.clipboard == p.clipboard
                        && t.profile.audio == p.audio
                        && t.profile.limits == p.limits
                        && t.profile.resolution == p.resolution
                        && t.profile.all_screens == p.all_screens
                        && t.profile.force_adaptive == p.force_adaptive
                        && t.profile.sharing == p.sharing
                        && t.profile.microphone == p.microphone
                        || (t.profile.name == p.name && t.profile.folder == p.folder))
            })
            .max_by_key(|t| (t.live(), t.error.is_none(), t.id == self.active))
    }
    pub fn preview_import(&mut self, path: String) -> Job {
        let _ = self.work(FilePath(path));
        self.work(Submit)
    }
    fn export_profiles(&mut self) -> Job {
        let state = &mut self.desk;
        let items = state
            .export
            .selected
            .iter()
            .filter_map(|&i| self.saved.get(i).cloned())
            .collect::<Vec<_>>();
        if items.is_empty() {
            state.error = Some("Selecciona al menos un perfil.".into());
            return Task::none();
        }
        if state.file_path.trim().is_empty() {
            return self.work(PickFile);
        }
        let format = state.export.format;
        let path = state.file_path.clone();
        state.error = None;
        state.export.writing = true;
        state.picker_id += 1;
        let id = state.picker_id;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    profiles::export(&path, &items, format)
                        .map(|path| path.display().to_string())
                        .map_err(|e| e.to_string())
                })
                .await
                .unwrap_or_else(|_| Err("No se pudo exportar el archivo.".into()))
            },
            move |result| Message::Work(ExportDone(id, result)),
        )
    }
    pub fn reset_profile_scroll(&mut self) -> Job {
        self.desk.offsets[List::Sidebar as usize] = 0.;
        self.desk.offsets[List::Catalog as usize] = 0.;
        Task::batch(
            ["profile-tree", "profile-catalog"]
                .map(|id| operation::snap_to(id, iced::widget::scrollable::RelativeOffset::START)),
        )
    }
    pub fn work(&mut self, action: Action) -> Job {
        let exporting = self.desk.dialog == Some(Dialog::Export);
        if self.desk.dialog == Some(Dialog::Sync) && self.desk.sync.busy {
            return Task::none();
        }
        if exporting && self.desk.export.writing && !matches!(action, ExportDone(..)) {
            return Task::none();
        }
        match action {
            LayoutMode(layout) => return self.show_mosaic(Some(layout)),
            ResumeMosaic => return self.show_mosaic(None),
            OpenSpace(index) => return self.open_space(index),
            IncludeProfiles(value) => {
                if self.desk.dialog == Some(Dialog::SaveSpace) {
                    self.desk.include_profiles = value;
                    self.desk.error = None;
                }
            }
            AllPanes => {
                self.desk.mosaic.space = None;
                return self.show_mosaic(Some(Layout::Grid));
            }
            Split(event) => {
                if self.tiled() {
                    self.desk.mosaic.resize(event);
                    self.resize_at = Some(std::time::Instant::now() + Duration::from_millis(240));
                }
            }
            Sidebar => {
                self.release();
                self.desk.field = None;
                if self.full {
                    self.desk.drawer = self.size.width < BREAKPOINT;
                    self.prefs.hide_sidebar = false;
                    return self.fullscreen();
                }
                if self.size.width < BREAKPOINT {
                    self.desk.drawer = !self.desk.drawer;
                } else {
                    self.prefs.hide_sidebar = !self.prefs.hide_sidebar;
                    self.prefs_error = self.prefs.save().is_err();
                    self.schedule();
                }
            }
            FilterBy(scope) => {
                self.desk.scope = scope;
                self.desk.field = None;
                return self.reset_profile_scroll();
            }
            Fold(name) => {
                if !self.desk.folded.remove(&name) {
                    self.desk.folded.insert(name);
                }
            }
            Focus(field) => {
                self.release();
                self.desk.field = Some(field);
                if field == Field::Search {
                    if self.size.width < BREAKPOINT {
                        self.desk.drawer = true;
                    } else {
                        self.prefs.hide_sidebar = false;
                        self.schedule();
                    }
                }
                let id = if field == Field::Quick {
                    "quick"
                } else {
                    "filter"
                };
                let task = operation::focus(id);
                if self.full {
                    return self.fullscreen().chain(task);
                }
                return task;
            }
            StopEditing => self.leave_editor(),
            QuickInput(s) => self.desk.quick = s,
            QuickOpen => {
                let server = std::mem::take(&mut self.desk.quick).trim().to_owned();
                let target = Profile { server, ..blank() };
                let endpoint = target.endpoint();
                let mut matches = self.saved.iter().enumerate().filter(|(_, p)| {
                    !target.server.is_empty()
                        && ((endpoint.is_some() && p.endpoint() == endpoint)
                            || p.name.eq_ignore_ascii_case(&target.server))
                });
                if let Some((i, p)) = matches.next() {
                    // A label can refer to another host. When a label or more
                    // than one account matches, let the user confirm the target.
                    if endpoint.is_some() && p.endpoint() == endpoint && matches.next().is_none() {
                        return self.connect_saved(i);
                    }
                    return self.open_form(p.clone(), Some(i));
                }
                return self.open_form(target, None);
            }
            Controls(id) => {
                if let Some(t) = self.tabs.iter().find(|t| t.id == id) {
                    if !t.live() {
                        return self.update(Message::Select(id));
                    }
                    let show = !self.panel || self.active != id;
                    self.select(id);
                    self.panel = show;
                    self.schedule();
                }
            }
            Browse(i) => {
                self.desk.tab_menu = None;
                return self.connect_saved(i);
            }
            SetFolder(s) => self.set_form_folder(s),
            FavoriteForm => {
                self.form.favorite = !self.form.favorite;
            }
            TransferTab(target) => {
                if matches!(
                    self.desk.dialog,
                    Some(Dialog::Import | Dialog::Export | Dialog::Sync)
                ) && matches!(target, Dialog::Import | Dialog::Export | Dialog::Sync)
                {
                    return self.work(Show(target));
                }
            }
            ExportFormat(format) => {
                let state = &mut self.desk;
                if exporting && state.export.format != format {
                    state.export.format = format;
                    if format == profiles::Format::Rdp && state.export.selected.len() != 1 {
                        state.export.selected.clear();
                    }
                    if format == profiles::Format::Json && state.export.selected.is_empty() {
                        state.export.selected.extend(0..self.saved.len());
                    }
                    state.file_path.clear();
                    state.picking = false;
                    state.error = None;
                }
            }
            ExportOne(i) => {
                if exporting && i < self.saved.len() {
                    let selected = &mut self.desk.export.selected;
                    if self.desk.export.format == profiles::Format::Rdp {
                        selected.clear();
                    }
                    if !selected.remove(&i) {
                        selected.insert(i);
                    }
                    self.desk.error = None;
                }
            }
            ExportAll => {
                if exporting && self.desk.export.format == profiles::Format::Json {
                    let selected = &mut self.desk.export.selected;
                    if selected.len() == self.saved.len() {
                        selected.clear();
                    } else {
                        selected.extend(0..self.saved.len());
                    }
                    self.desk.error = None;
                }
            }
            ExportDone(id, result) => {
                if exporting && self.desk.export.writing && id == self.desk.picker_id {
                    self.desk.export.writing = false;
                    match result {
                        Ok(path) => self.desk.export.completed = Some(path),
                        Err(e) => self.desk.error = Some(e),
                    }
                }
            }
            Show(dialog) => {
                self.desk.sync.reset();
                self.desk.offsets[List::Export as usize] = 0.;
                self.desk.offsets[List::Preview as usize] = 0.;
                self.release();
                self.leave_editor();
                self.desk.dialog = Some(dialog);
                self.desk.picking = false;
                self.desk.picker_id += 1;
                self.desk.error = None;
                self.desk.pending.clear();
                self.desk.folder.clear();
                self.desk.file_path.clear();
                self.desk.export = Export::default();
                match dialog {
                    Dialog::Sync => return operation::focus("sync-folder"),
                    Dialog::Import => return operation::focus("file-path"),
                    Dialog::Export => {
                        self.desk.export.selected.extend(0..self.saved.len());
                        return operation::focus("file-path");
                    }
                    Dialog::Folder => return operation::focus("new-folder"),
                    Dialog::SaveSpace => {
                        if self.active != HOME && !self.desk.mosaic.ids.contains(&self.active) {
                            self.desk.mosaic.space = None;
                            self.sync_mosaic();
                        }
                        self.desk.include_profiles = false;
                        self.desk.space_name = self.desk.mosaic.space.clone().unwrap_or_default();
                        if let Err(e) = self.space_snapshot(String::new())
                            && !self.needs_profiles()
                        {
                            self.desk.error = Some(e.into());
                        }
                        return operation::focus("space-name");
                    }
                    Dialog::DeleteSpace(_) | Dialog::MissingSpace(_) | Dialog::CloseAll => {}
                }
            }
            Cancel => {
                self.desk.sync.reset();
                self.desk.picking = false;
                self.desk.dialog = None;
                self.desk.export = Export::default();
                self.desk.file_path.clear();
                self.desk.pending.clear();
                self.desk.error = None;
            }
            Name(name) if self.desk.dialog == Some(Dialog::SaveSpace) => {
                self.desk.space_name = name;
                self.desk.error = None;
            }
            Name(name) => self.desk.folder = name,
            PickFile => {
                if !self.desk.picking
                    && matches!(self.desk.dialog, Some(Dialog::Import | Dialog::Export))
                    && let Some(win) = self.window
                {
                    self.desk.picking = true;
                    self.desk.picker_id += 1;
                    return picker::open(
                        win,
                        self.desk.picker_id,
                        exporting.then_some(self.desk.export.format),
                    );
                }
            }
            Picked(id, selection) => {
                if matches!(self.desk.dialog, Some(Dialog::Import | Dialog::Export))
                    && self.desk.picking
                    && id == self.desk.picker_id
                {
                    self.desk.picking = false;
                    match selection {
                        Ok(Some(path)) if exporting => return self.work(FilePath(path)),
                        Ok(Some(path)) => return self.preview_import(path),
                        Err(error) => self.desk.error = Some(error.into()),
                        Ok(None) => {}
                    }
                }
            }
            FilePath(s) => {
                self.desk.picking = false;
                self.desk.file_path = s;
                self.desk.pending.clear();
                self.desk.error = None;
            }
            Submit => match self.desk.dialog {
                Some(Dialog::Sync) => {}
                Some(Dialog::SaveSpace) => self.submit_space(None),
                Some(Dialog::DeleteSpace(i)) => self.submit_space(Some(i)),
                Some(Dialog::MissingSpace(_)) => return self.work(Cancel),
                Some(Dialog::Folder) => {
                    let name = self.desk.folder.trim().to_string();
                    if name.is_empty()
                        || name.chars().count() > 48
                        || self.folders().iter().any(|n| n.eq_ignore_ascii_case(&name))
                    {
                        self.desk.error =
                            Some("Escribe un nombre único de hasta 48 caracteres.".into());
                        return Task::none();
                    }
                    self.prefs.folders.push(name.clone());
                    if self.prefs.save().is_err() {
                        self.prefs.folders.pop();
                        self.desk.error = Some("No se pudo guardar la carpeta.".into());
                        return Task::none();
                    }
                    if self.form_open {
                        self.set_form_folder(name);
                    } else {
                        self.filter.clear();
                        self.desk.scope = Scope::All;
                    }
                    self.desk.dialog = None;
                }
                Some(Dialog::Export) => {
                    if !self.desk.picking && self.desk.export.completed.is_none() {
                        return self.export_profiles();
                    }
                }
                Some(Dialog::Import) => {
                    if self.desk.pending.is_empty() {
                        match profiles::import(&self.desk.file_path, &self.saved) {
                            Ok(v) => {
                                self.desk.pending = v;
                                self.desk.error = None;
                            }
                            Err(e) => self.desk.error = Some(e.to_string()),
                        }
                    } else {
                        let mut list = self.saved.clone();
                        list.extend_from_slice(&self.desk.pending);
                        let first = self.saved.len();
                        if self.save(list) {
                            self.filter.clear();
                            self.desk.scope = Scope::All;
                            self.desk.pending.clear();
                            self.desk.dialog = None;
                            if self.saved.len() == first + 1 && !self.form_open {
                                return self.open_form(self.saved[first].clone(), Some(first));
                            }
                        } else {
                            self.desk.error = Some("No se pudo guardar el catálogo.".into());
                        }
                    }
                }
                Some(Dialog::CloseAll) => {
                    self.tabs.clear();
                    let closing = std::mem::take(&mut self.windows);
                    let close = Task::batch(closing.into_keys().map(iced::window::close));
                    self.capture = false;
                    self.select(HOME);
                    self.desk.dialog = None;
                    if self.full {
                        return self.fullscreen().chain(close);
                    }
                    return close;
                }
                None => {}
            },
        }
        Task::none()
    }
}
