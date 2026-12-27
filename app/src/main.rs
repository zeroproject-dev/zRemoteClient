#![cfg_attr(
    all(windows, not(debug_assertions), not(feature = "test-desktop")),
    windows_subsystem = "windows"
)]
mod limits;
#[cfg(target_os = "linux")]
mod linux_graphics;
mod locale;
mod monitors;
mod mosaic;
use locale::{Appearance, Language, tr};

// Format strings stay literals so Rust checks arguments in both languages.
macro_rules! localized_format {
    ($es:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if crate::locale::english() {
            format!($en $(,$arg)*)
        } else {
            format!($es $(,$arg)*)
        }
    };
}
mod accounts;
mod audio;
mod availability;
mod bindings;
mod capture;
mod certificates;
mod cli;
mod commands;
mod display;
#[cfg(feature = "test-desktop")]
mod exercise;
mod frame;
#[cfg(feature = "test-desktop")]
mod trial;
mod vault;
mod video;
#[cfg(feature = "test-desktop")]
mod windows_lab;
#[cfg(all(target_os = "linux", feature = "test-desktop", not(test)))]
mod xrdp_lab;
use display::{Mode, Preferences};
mod access;
mod history;
mod icons;
mod identity;
mod keys;
mod native;
mod paste;
mod picker;
mod pointer;
mod profiles;
mod recovery;
#[cfg(test)]
mod routing_tests;
mod screen;
mod session;
mod sharing;
#[cfg(windows)]
mod shortcuts;
mod spaces;
mod sync;
mod templates;
mod ui;
mod updates;
mod windows;
mod workspace;
use workspace::{Action, Field, Layout, Workspace};
#[cfg(all(test, feature = "test-desktop"))]
mod xrdp_test;

use iced::{Element, Event, Size, Subscription, Task, keyboard, mouse, widget::operation, window};
use session::{Engine, Input, Link, Notice, Profile};
use std::{collections::BTreeSet, time::Duration};
use zeroize::Zeroizing;

// Multiple changes coalesce into a single pending repaint, even if they
// arrive before the UI subscribes. Idle or hidden sessions need no timer.
static DIRTY: tokio::sync::Notify = tokio::sync::Notify::const_new();
fn wake() {
    DIRTY.notify_one();
}
fn repaint_events() -> impl iced::futures::Stream<Item = Message> {
    iced::futures::stream::unfold((), |()| async {
        tokio::time::sleep(Duration::from_millis(3)).await;
        DIRTY.notified().await;
        Some((Message::Poll, ()))
    })
}
fn deadline_event(at: &std::time::Instant) -> impl iced::futures::Stream<Item = Message> + use<> {
    let at = *at;
    iced::futures::stream::once(async move {
        tokio::time::sleep_until(at.into()).await;
        Message::Poll
    })
}
const HOME: u64 = 0;
type Job = Task<Message>;
#[derive(Clone)]
enum Message {
    Updates(updates::Action),
    Host(String),
    User(String),
    Password(String),
    RememberPassword(bool),
    Reuse(Option<accounts::Source>),
    ForgetPassword,
    AccountDone(accounts::Outcome),
    Label(String),
    Filter(String),
    Scrolled(workspace::List, f32),
    Choose(Engine),
    FormClipboard(paste::Direction),
    FormAudio(audio::Playback),
    FormLimits(limits::Limits),
    FormResolution(display::Choice),
    FormScaling(Mode),
    Screen(display::Action),
    Dimension(usize, String),
    SessionLimits(u64, limits::Limits),
    FormMic(bool),
    AllScreens(bool),
    Template(templates::Action),
    Resources(sharing::Action),
    Sync(sync::Action),
    Access(access::Method),
    Via(String),
    SessionAudio(u64, audio::Playback),
    SessionClipboard(u64, paste::Direction),
    Select(u64),
    TabPress(u64),
    Transfer(u64),
    Child(window::Id, Box<Message>),
    Open(usize),
    Favorite(usize),
    Work(Action),
    Save,
    Connect,
    Disconnect(u64),
    Edit(u64),
    RememberCertificate(u64, bool),
    Trust(u64, bool),
    LocalKeyboard,
    PasteHost,
    PasteLoaded(u64, u64, paste::Loaded),
    PasteRead(u64, u64, Option<Zeroizing<String>>),
    ExpirePaste(u64, u64),
    Full,
    Settings,
    Binding(bindings::Edit),
    ReconnectPref,
    RestorePref,
    GraphicsPref,
    SetLanguage(Language),
    SetAppearance(Appearance),
    ChangeMode(Mode),
    ToggleBar,
    ToggleCursorHide,
    AutoCheck,
    CheckNow,
    Checked(u64, String, availability::Status),
    Panel,
    SendCad,
    Pointer(u64, Input),
    Poll,
    System(Event, window::Id),
    Drag,
    Minimize,
    Maximize,
    Maximized(frame::Info),
    Exit,
    Search,
    SetNla(bool),
    Switch,
    ConfirmExit(bool),
    ConfirmClose(bool),
    Commands(commands::Action),
    Media(u64, capture::Action),
    History(history::Action),
    ShowTabMenu,
    TabQuery(String),
    CloseTabMenu,
    OpenNew,
    HideForm,
    Resize(window::Direction),
    #[cfg(feature = "test-desktop")]
    Test(exercise::Step),
    #[cfg(feature = "test-desktop")]
    Trial,
}
// Text input messages, especially the password, must not appear in debug logs.
impl std::fmt::Debug for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(concat!(env!("ZRC_PRODUCT"), " event"))
    }
}

struct Tab {
    capture: capture::Capture,
    id: u64,
    profile: Profile,
    link: Link,
    cert: Option<certificates::Challenge>,
    error: Option<String>,
    size: [u32; 2],
    mode: Mode,
    cursor: pointer::Cursor,
    fallback: bool,
    requested: (u16, u16),
    resizing: Option<std::time::Instant>,
    keys: std::collections::BTreeMap<u16, u16>,
    buttons: u16,
    pointer: (u16, u16),
}
impl Tab {
    fn live(&self) -> bool {
        self.size[0] != 0 && self.error.is_none() && self.cert.is_none()
    }
    fn release(&mut self) {
        self.link.clip.cancel();
        self.release_input();
    }
    fn release_input(&mut self) {
        for key in std::mem::take(&mut self.keys)
            .into_values()
            .collect::<BTreeSet<_>>()
        {
            self.link.send(Input::Key(key, false))
        }
        self.release_mouse()
    }
    fn release_mouse(&mut self) {
        for flag in [0x1000, 0x2000, 0x4000] {
            if self.buttons & flag != 0 {
                self.link
                    .send(Input::Mouse(flag, self.pointer.0, self.pointer.1))
            }
        }
        self.buttons = 0;
    }
    fn pointer(&mut self, ev: Input) {
        if let Input::Mouse(flags, x, y) = ev {
            self.pointer = (x, y);
            let mask = flags & 0x7000;
            if mask != 0 {
                if flags & 0x8000 != 0 {
                    // Some servers apply a middle click at their last MOVE position.
                    if mask == 0x4000 {
                        self.link.send(Input::Mouse(0x0800, x, y));
                    }
                    self.buttons |= mask
                } else if self.buttons & mask != 0 {
                    self.buttons &= !mask
                } else {
                    return;
                }
            }
            self.link.send(ev)
        }
    }
}
struct App {
    updates: updates::Updates,
    windows: std::collections::BTreeMap<window::Id, App>,
    detached: bool,
    placement: windows::Placement,
    recovery: recovery::Tracker,
    history: history::Log,
    tabs: Vec<Tab>,
    active: u64,
    next: u64,
    form_open: bool,
    form: Profile,
    secret: Zeroizing<String>,
    remember_password: bool,
    reuse: Option<accounts::Source>,
    account_busy: bool,
    saved: Vec<Profile>,
    templates: templates::Book,
    editing: Option<usize>,
    filter: String,
    desk: Workspace,
    feedback: Option<(String, bool)>,
    full: bool,
    maximized: bool,
    restore_zoom: bool,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    span: Option<monitors::Restore>,
    tools: bool,
    prefs: Preferences,
    monitor: availability::Monitor,
    #[cfg(windows)]
    shell_capture: bool,
    settings: bool,
    binding_editor: bindings::Edit,
    prefs_error: bool,
    resize_at: Option<std::time::Instant>,
    trim_at: Option<std::time::Instant>,
    paint_at: Option<std::time::Instant>,
    minimized: bool,
    switcher: bool,
    switch_focus: usize,
    panel: bool,
    confirm: Option<u64>,
    capture: bool,
    focused: bool,
    clipboard_files: paste::Retained,
    clipboard_owner: Option<(u64, paste::Direction, paste::Channel)>,
    right_alt: bool,
    window: Option<window::Id>,
    size: Size,
    scale: f32,
    unreadable: bool,
    #[cfg(feature = "test-desktop")]
    test: Option<exercise::Test>,
    #[cfg(feature = "test-desktop")]
    trial: Option<trial::Run>,
}

fn blank() -> Profile {
    Profile {
        engine: if native::available() {
            Engine::FreeRDP
        } else {
            Engine::IronRDP
        },
        ..Profile::default()
    }
}

impl App {
    fn boot() -> (Self, Job) {
        #[cfg(target_os = "macos")]
        monitors::snapshot();
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        #[cfg(all(target_os = "linux", feature = "test-desktop", not(test)))]
        if std::env::args().any(|v| v == "--span-lab") {
            let mut app = Self::empty(Preferences::default());
            xrdp_lab::screens(&mut app).expect("Display laboratory");
            return (app, Task::none());
        }
        let entries = profiles::load();
        let unreadable = entries.is_err();
        let mut app = Self::empty(Preferences::load());
        locale::apply(app.prefs.language, app.prefs.appearance);
        app.saved = entries.unwrap_or_default();
        app.templates = templates::Book::load();
        app.templates.resolve(&mut app.saved);
        app.desk.spaces = spaces::Book::load();
        app.unreadable = unreadable;
        app.feedback =
            unreadable.then(|| ("No se pudo leer el catálogo de conexiones.".into(), true));
        #[cfg(feature = "test-desktop")]
        if std::env::args().any(|v| v == "--verificar") {
            return exercise::boot(app);
        }
        #[cfg(feature = "test-desktop")]
        if std::env::args().any(|v| v == "--ensayo") {
            return trial::boot(app);
        }
        app.history = history::Log::load();
        let job = if app.prefs.auto_check {
            app.refresh_status()
        } else {
            Task::none()
        };
        let check = app.start_updates();
        (app, Task::batch([job, check]))
    }
    fn empty(prefs: Preferences) -> Self {
        Self {
            updates: Default::default(),
            windows: Default::default(),
            detached: false,
            placement: Default::default(),
            recovery: Default::default(),
            history: Default::default(),
            tabs: vec![],
            active: HOME,
            next: 1,
            form_open: false,
            form: blank(),
            secret: Zeroizing::default(),
            remember_password: false,
            reuse: None,
            account_busy: false,
            saved: Vec::new(),
            templates: Default::default(),
            editing: None,
            filter: String::new(),
            desk: Workspace::default(),
            feedback: None,
            full: false,
            maximized: false,
            restore_zoom: false,
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            span: None,
            tools: false,
            prefs,
            monitor: availability::Monitor::default(),
            #[cfg(windows)]
            shell_capture: false,
            settings: false,
            binding_editor: Default::default(),
            prefs_error: false,
            resize_at: None,
            trim_at: None,
            paint_at: None,
            minimized: false,
            switcher: false,
            switch_focus: 0,
            panel: false,
            confirm: None,
            capture: false,
            focused: true,
            clipboard_files: Default::default(),
            clipboard_owner: None,
            right_alt: false,
            window: None,
            size: Size::new(1330., 820.),
            scale: 1.,
            unreadable: false,
            #[cfg(feature = "test-desktop")]
            test: None,
            #[cfg(feature = "test-desktop")]
            trial: None,
        }
    }
    fn active(&self) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == self.active)
    }
    fn current(&mut self) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == self.active)
    }
    fn release(&mut self) {
        if let Some(t) = self.current() {
            t.release()
        }
    }
    fn select(&mut self, id: u64) {
        if id != HOME && !self.tabs.iter().any(|t| t.id == id) {
            return;
        }
        self.release();
        self.leave_editor();
        if id == HOME && self.active != HOME {
            self.desk.offsets[workspace::List::Catalog as usize] = 0.;
        }
        self.active = id;
        self.schedule();
        self.switcher = false;
        if id == HOME {
            self.panel = false
        }
        self.tools = false;
    }
    fn dismiss(&mut self, id: u64) {
        self.take_tab(id);
    }
    fn take_tab(&mut self, id: u64) -> Option<Tab> {
        let pos = self.tabs.iter().position(|t| t.id == id)?;
        let mut tab = self.tabs.remove(pos);
        tab.release();
        if self.tabs.is_empty() {
            self.capture = false;
        }
        if self.active == id {
            let next = self
                .tabs
                .get(pos)
                .or_else(|| self.tabs.last())
                .map_or(HOME, |t| t.id);
            self.select(next);
        } else {
            self.schedule();
        }
        Some(tab)
    }
    fn open_form(&mut self, p: Profile, idx: Option<usize>) -> Job {
        // Keep the desktop and its geometry in place behind the editor.
        self.release();
        self.leave_editor();
        self.switcher = false;
        self.form_open = true;
        self.desk.retry_slot = None;
        self.desk.custom_size = templates::custom_size(&p);
        self.desk.template = templates::Editor::default();
        if p.follow_folder && self.templates.has_folder(&p.folder) {
            self.desk.template.choice = templates::Choice::Folder;
        }
        self.desk.resources = !p.sharing.empty();
        self.form = p;
        self.editing = idx;
        self.reset_account();
        operation::focus(if self.form.server.is_empty() {
            "host"
        } else if self.form.username.is_empty() {
            "username"
        } else if self.remember_password {
            "name"
        } else {
            "password"
        })
    }
    fn close_form(&mut self) {
        self.form_open = false;
        self.desk.retry_slot = None;
        self.form = blank();
        self.desk.custom_size = None;
        self.editing = None;
        self.reset_account();
    }
    fn spawn(&mut self, profile: Profile, secret: Zeroizing<String>, pin: Option<[u8; 32]>) {
        // Re-entering credentials for a failed member must retain its slot.
        if let Some(id) = self.desk.retry_slot.take()
            && let Some(index) = self
                .tabs
                .iter()
                .position(|t| t.id == id && t.error.is_some())
        {
            self.panel = false;
            let target = self.target_for(index, self.tabs.len());
            self.tabs.remove(index);
            self.add_session(id, profile, Some(secret), pin, target);
            self.tabs[index..].rotate_right(1);
            self.select(id);
            return;
        }
        let id = self.next;
        self.next += 1;
        self.panel = false;
        let (w, h) =
            if profile.display_mode(self.prefs.mode) == Mode::Adaptive && !self.tabs.is_empty() {
                self.target_for(self.tabs.len(), self.tabs.len() + 1)
            } else {
                self.target()
            };
        self.add_session(id, profile, Some(secret), pin, (w, h));
        self.select(id);
        self.panel = false;
    }
    fn add_session(
        &mut self,
        id: u64,
        profile: Profile,
        secret: Option<vault::Secret>,
        pin: Option<[u8; 32]>,
        target: (u16, u16),
    ) {
        // A saved spanning preference must not prevent login after changing
        // the macOS Spaces setting. Only adjust this running session.
        #[cfg(target_os = "macos")]
        let profile = Profile {
            all_screens: profile.all_screens && monitors::supported(),
            ..profile
        };
        let (w, h) = profile.resolution.map_or(target, |r| (r.width, r.height));
        let link = session::start_configured(profile.clone(), secret, (w, h), pin, &self.prefs);
        self.push_tab(id, profile, link, (w, h), None);
    }
    fn push_tab(
        &mut self,
        id: u64,
        profile: Profile,
        link: session::Link,
        (w, h): (u16, u16),
        error: Option<String>,
    ) {
        let mode = profile.display_mode(self.prefs.mode);
        self.tabs.push(Tab {
            capture: Default::default(),
            id,
            profile,
            link,
            cert: None,
            error,
            size: [0, 0],
            mode,
            cursor: pointer::Cursor::Default,
            fallback: false,
            requested: (w, h),
            resizing: None,
            keys: Default::default(),
            buttons: 0,
            pointer: (0, 0),
        });
    }
    fn template_profile(&self) -> Result<Profile, &'static str> {
        let mut p = self.form.clone();
        if let (Some(r), Some([width, height])) = (p.resolution, &self.desk.custom_size) {
            p.resolution = Some(
                display::Resolution::new(
                    width.parse().unwrap_or(0),
                    height.parse().unwrap_or(0),
                    r.stretch,
                )
                .map(|v| v.scaled(r.mode()))?,
            );
        }
        Ok(p)
    }
    fn validate(&self) -> anyhow::Result<Profile> {
        let mut p = self
            .template_profile()
            .map_err(|msg| anyhow::anyhow!(msg))?;
        p.server = p.server.trim().to_owned();
        p.name = p.name.trim().to_owned();
        p.username = p.username.trim().to_owned();
        p.folder = p.folder.trim().to_owned();
        let (host, _) = p.address()?;
        if p.name.is_empty() {
            p.name = host
        }
        Ok(p)
    }
    fn save(&mut self, list: Vec<Profile>) -> bool {
        if self.unreadable || profiles::save(&list).is_err() {
            self.feedback = Some(("No se pudo guardar el catálogo de perfiles.".into(), true));
            false
        } else {
            self.saved = list;
            true
        }
    }
    fn subscription(&self) -> Subscription<Message> {
        let events = iced::event::listen_with(|e, _, id| match e {
            Event::Window(window::Event::RedrawRequested(_)) => None,
            Event::Window(_)
            | Event::Keyboard(_)
            | Event::Mouse(
                mouse::Event::CursorMoved { .. }
                | mouse::Event::ButtonPressed(mouse::Button::Left)
                | mouse::Event::CursorLeft
                | mouse::Event::ButtonReleased(_),
            ) => Some(Message::System(e, id)),
            _ => None,
        });
        let events = if self.prefs.auto_check && !self.saved.is_empty() {
            Subscription::batch([
                events,
                iced::time::every(Duration::from_secs(60)).map(|_| Message::CheckNow),
            ])
        } else {
            events
        };
        let events = if self.prefs.updates.automatic && updates::install::enabled() {
            Subscription::batch([
                events,
                iced::time::every(Duration::from_secs(1800))
                    .map(|_| Message::Updates(updates::Action::Tick)),
            ])
        } else {
            events
        };
        if self.tabs.is_empty() && self.windows.is_empty() {
            return events;
        }
        let until = self
            .windows
            .values()
            .chain(std::iter::once(self))
            .flat_map(|w| [w.resize_at, w.trim_at].into_iter().flatten())
            .chain(self.paint_at)
            .chain(
                self.clipboard_owner
                    .as_ref()
                    .and_then(|(_, _, channel)| channel.deadline()),
            )
            .min();
        Subscription::batch([
            events,
            Subscription::run(repaint_events),
            iced::time::every(Duration::from_secs(1)).map(|_| Message::Poll),
            until.map_or_else(Subscription::none, |at| {
                Subscription::run_with(at, deadline_event)
            }),
        ])
    }
    fn poll(&mut self) {
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if let Some(span) = &mut self.span {
            span.refresh(self.placement.native_id);
        }
        #[cfg(all(windows, feature = "test-desktop"))]
        if self.active == HOME
            && let Some(test) = &mut self.test
        {
            test.hidden_polls += 1;
        }
        let tiled = self.tiled();
        let mut capture_done = false;
        for t in &mut self.tabs {
            capture_done |= t.capture.poll();
            while let Ok(notice) = t.link.notices.try_recv() {
                match notice {
                    Notice::Certificate(fp, reply, gateway) => {
                        t.capture.stop();
                        t.release();
                        t.cert = certificates::Challenge::for_peer(&t.profile, fp, reply, gateway)
                    }
                    Notice::Fallback => {
                        t.fallback = true;
                        t.resizing = None;
                        if t.mode == Mode::Adaptive {
                            t.mode = Mode::Fit;
                        }
                    }
                    Notice::End(error) => {
                        t.capture.stop();
                        t.link.clip.reset();
                        t.link.retire();
                        t.cursor = pointer::Cursor::Default;
                        t.size = [0, 0];
                        t.keys.clear();
                        t.buttons = 0;
                        t.resizing = None;
                        t.cert = None;
                        t.error = Some(error)
                    }
                }
            }
            if let Ok(mut frame) = t.link.frame.lock() {
                if frame.visible() && frame.size[0] != 0 {
                    frame.sample(std::time::Instant::now(), t.link.traffic.totals());
                }
                if frame.retry != 0 {
                    t.cursor = pointer::Cursor::Default;
                    t.keys.clear();
                    t.buttons = 0;
                    t.resizing = None;
                }
                if let Some(cursor) = frame.cursor.take() {
                    t.cursor = cursor;
                }
                if t.size[0] == 0
                    && frame.size[0] != 0
                    && frame.size != [t.requested.0 as u32, t.requested.1 as u32]
                {
                    if let Some(r) = t.profile.resolution
                        && t.mode != Mode::Adaptive
                        && !t.fallback
                    {
                        // Some hosts start at their previous size. Request the fixed
                        // size once through DISP, then scale any size they return.
                        t.requested = (r.width, r.height);
                        t.link.send(Input::Resize(r.width, r.height));
                        t.resizing = Some(std::time::Instant::now());
                    } else {
                        t.requested = (0, 0);
                    }
                }
                if t.size[0] == 0
                    && frame.size[0] != 0
                    && ((tiled && self.desk.mosaic.ids.contains(&t.id)) || t.id == self.active)
                    && t.mode == Mode::Adaptive
                {
                    self.resize_at = Some(std::time::Instant::now() + Duration::from_millis(240));
                }
                t.size = frame.size;
                if t.size == [t.requested.0 as u32, t.requested.1 as u32] {
                    t.resizing = None
                }
            }
        }
        if self.desk.screen.is_some() && !self.active().is_some_and(Tab::live) {
            self.desk.screen = None;
        }
        if self.desktop_focused()
            && let Some(t) = self.active()
        {
            t.finish_paste();
        }
        if capture_done
            || self
                .trim_at
                .is_some_and(|deadline| std::time::Instant::now() >= deadline)
        {
            self.track_visibility();
        }
        self.adapt();
    }
    fn fullscreen(&mut self) -> Job {
        self.release();
        self.full = !self.full;
        self.schedule();
        self.tools = false;
        self.panel = false;
        self.switcher = false;
        if let Some(id) = self.window {
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            {
                if self.full
                    && let Some(tab) = self.active().filter(|t| t.live() && t.profile.all_screens)
                    && let Some(placement) = monitors::enter(self.placement.native_id, tab.size)
                {
                    #[cfg(target_os = "linux")]
                    let global = placement.global();
                    self.span = Some(placement);
                    #[cfg(any(windows, target_os = "macos"))]
                    return frame::sync(id, true);
                    #[cfg(target_os = "linux")]
                    if global {
                        return frame::sync(id, true);
                    }
                }
                if !self.full
                    && let Some(placement) = self.span.take()
                {
                    #[cfg(target_os = "linux")]
                    let global = placement.global();
                    placement.leave(self.placement.native_id);
                    #[cfg(any(windows, target_os = "macos"))]
                    return frame::sync(id, false);
                    #[cfg(target_os = "linux")]
                    if global {
                        return frame::sync(id, false);
                    }
                }
            }
            // winit clamps maximized borderless windows to rcWork (the desktop
            // minus the taskbar). Clear WS_MAXIMIZE before entering fullscreen
            // and restore the original zoom state only after leaving it.
            if self.full {
                self.restore_zoom = cfg!(windows) && self.maximized;
            }
            let mode = window::set_mode(
                id,
                if self.full {
                    window::Mode::Fullscreen
                } else {
                    window::Mode::Windowed
                },
            );
            let change = match (self.full, self.restore_zoom) {
                (true, true) => window::maximize(id, false).chain(mode),
                (false, true) => mode.chain(window::maximize(id, true)),
                _ => mode,
            };
            change.chain(frame::sync(id, self.full))
        } else {
            Task::none()
        }
    }

    fn key(&mut self, event: keyboard::Event) -> Job {
        use keyboard::{
            Event as K,
            key::{Code as C, Physical},
        };
        let (physical, logical, mods, down, repeat) = match event {
            K::KeyPressed {
                physical_key,
                key,
                modifiers,
                repeat,
                ..
            } => (physical_key, key, modifiers, true, repeat),
            K::KeyReleased {
                physical_key,
                key,
                modifiers,
                ..
            } => (physical_key, key, modifiers, false, false),
            _ => return Task::none(),
        };
        let key = match physical {
            Physical::Code(c) => c,
            _ if logical == keyboard::Key::Named(keyboard::key::Named::F11) => C::F11,
            _ => return Task::none(),
        };
        if self.placement.drag.is_some() || self.desk.mosaic.tile_drag.is_some() {
            if down && key == C::Escape {
                self.placement.drag = None;
                self.desk.mosaic.tile_drag = None;
            }
            return Task::none();
        }
        // Track AltGr even while a local field owns the keyboard.
        if key == C::AltRight {
            self.right_alt = down;
        }
        use bindings::Command as Cmd;
        let right_alt = self.right_alt;
        let physical_scan = keys::scan(key);
        let full_enter =
            mods.control() && mods.alt() && !right_alt && matches!(key, C::Enter | C::NumpadEnter);
        if self.full && full_enter && down && !repeat && !self.local_input() {
            return self.fullscreen();
        }
        if self.settings
            && self.binding_editor != bindings::Edit::Closed
            && (key == C::Escape
                || !matches!(
                    self.binding_editor,
                    bindings::Edit::List | bindings::Edit::Conflict
                ))
        {
            if down
                && !repeat
                && let Some(scan) = physical_scan
            {
                self.record_binding(scan, mods);
            }
            return Task::none();
        }
        let shortcut = if right_alt {
            None
        } else {
            self.prefs.bindings.lookup(physical_scan, mods).or_else(|| {
                // A virtual Wayland keyboard can assign F11 a temporary
                // physical code. Keep explicit physical bindings first, and
                // only recover the configured fullscreen shortcut locally.
                if logical == keyboard::Key::Named(keyboard::key::Named::F11)
                    && self.prefs.bindings.lookup(keys::scan(C::F11), mods) == Some(Cmd::Full)
                {
                    Some(Cmd::Full)
                } else {
                    None
                }
            })
        };
        // Always allow a way out before a focused field, modal, or guest can
        // consume the shortcut. Enter in a local form still belongs to the form.
        if self.full && down && !repeat && shortcut == Some(Cmd::Full) {
            return self.fullscreen();
        }
        if self.history.panel.is_some() {
            if down && !repeat && key == C::Escape {
                self.history.panel = None;
            }
            return Task::none();
        }
        if self.desk.commands.is_some() {
            if down && (!repeat || matches!(key, C::ArrowUp | C::ArrowDown)) {
                use commands::Action as A;
                return match key {
                    C::Escape => self.commands(A::Close),
                    C::ArrowUp | C::ArrowDown | C::Tab => {
                        self.commands(A::Move(key == C::ArrowUp || key == C::Tab && mods.shift()))
                    }
                    C::Enter | C::NumpadEnter => self.commands(A::Run(None)),
                    _ => Task::none(),
                };
            }
            return Task::none();
        }
        if let Some(menu) = &mut self.desk.tab_menu {
            if down {
                match key {
                    C::Escape => return self.update(Message::CloseTabMenu),
                    C::Enter | C::NumpadEnter if !repeat => {
                        let choice = menu
                            .entries
                            .get(menu.selected)
                            .map_or(Message::OpenNew, |&i| Message::Work(Action::Browse(i)));
                        return self.update(choice);
                    }
                    C::ArrowUp | C::ArrowDown | C::Tab => {
                        // The last stop is the fixed "Nueva conexión" button.
                        let count = menu.entries.len() + 1;
                        let back = key == C::ArrowUp || key == C::Tab && mods.shift();
                        menu.selected = (menu.selected + if back { count - 1 } else { 1 }) % count;
                        let y =
                            (menu.selected as f32 / count.saturating_sub(2).max(1) as f32).min(1.);
                        self.desk.offsets[workspace::List::Picker as usize] = y
                            * (count.saturating_sub(1) as f32 * 46.
                                - (self.size.height - workspace::BAR - 140.).min(310.))
                            .max(0.);
                        return operation::snap_to(
                            "tab-results",
                            iced::widget::scrollable::RelativeOffset { x: 0., y },
                        );
                    }
                    _ => {}
                }
            }
            return Task::none();
        }
        if self.desk.screen.is_some() {
            if down && !repeat {
                match key {
                    C::Escape => self.desk.screen = None,
                    C::Tab if mods.shift() => return operation::focus_previous(),
                    C::Tab => return operation::focus_next(),
                    C::Enter | C::NumpadEnter => {
                        return Task::done(Message::Screen(display::Action::Apply));
                    }
                    _ => {}
                }
            }
            return Task::none();
        }
        if self.desk.dialog.is_some() {
            if down && key == C::Tab && !repeat {
                return if mods.shift() {
                    operation::focus_previous()
                } else {
                    operation::focus_next()
                };
            }
            if down && key == C::Escape {
                return self.work(Action::Cancel);
            }
            return Task::none();
        }
        if self.form_open && self.confirm.is_none() {
            if down && !repeat {
                match key {
                    C::Escape => return self.update(Message::HideForm),
                    C::Tab if mods.shift() => return operation::focus_previous(),
                    C::Tab => return operation::focus_next(),
                    C::KeyS if mods.command() && !mods.alt() => return self.update(Message::Save),
                    _ => {}
                }
            }
            return Task::none();
        }
        if self.settings {
            if down && !repeat && (key == C::Escape || shortcut == Some(Cmd::Settings)) {
                self.settings = false;
            }
            return Task::none();
        }
        let ctrl = mods.command() && !right_alt;
        if self.confirm.is_some() {
            if down && key == C::Escape {
                self.confirm = None
            }
            return Task::none();
        }
        if self.switcher {
            if down {
                let count = self.all_tabs().count() + 1;
                match key {
                    C::Escape => self.switcher = false,
                    C::Enter | C::NumpadEnter if !repeat => {
                        let msg = self
                            .all_tabs()
                            .nth(self.switch_focus)
                            .map_or(Message::OpenNew, |t| Message::Select(t.id));
                        return self.update(msg);
                    }
                    C::ArrowUp | C::ArrowDown | C::Tab => {
                        let prev = key == C::ArrowUp || key == C::Tab && mods.shift();
                        self.switch_focus =
                            (self.switch_focus + if prev { count - 1 } else { 1 }) % count;
                        let y = self.switch_focus as f32 / (count - 1).max(1) as f32;
                        return operation::snap_to(
                            "session-list",
                            iced::widget::scrollable::RelativeOffset { x: 0., y },
                        );
                    }
                    _ => {}
                }
            }
            return Task::none();
        }
        if self.local_input() {
            if down && key == C::Escape {
                self.leave_editor();
            }
            return Task::none();
        }
        let desktop = self.active().is_some_and(Tab::live);
        if desktop && !self.focused {
            return Task::none();
        }
        // The escape chord remains local in both keyboard modes.
        if desktop && shortcut == Some(Cmd::Capture) {
            return if down && !repeat {
                self.update(Message::LocalKeyboard)
            } else {
                Task::none()
            };
        }
        let capture = self.capture && desktop;
        if down && !repeat && !capture {
            match key {
                _ if full_enter || shortcut == Some(Cmd::Full) => return self.fullscreen(),
                _ if shortcut == Some(Cmd::Search) => return self.update(Message::Search),
                _ if shortcut == Some(Cmd::Palette) => {
                    return self.commands(commands::Action::Open);
                }
                _ if shortcut == Some(Cmd::Open) => return self.update(Message::ShowTabMenu),
                _ if shortcut == Some(Cmd::Settings) => return self.update(Message::Settings),
                _ if shortcut == Some(Cmd::Switch) => return self.update(Message::Switch),
                _ if matches!(shortcut, Some(Cmd::Next | Cmd::Previous)) => {
                    let ids: Vec<_> = self.tabs.iter().map(|t| t.id).collect();
                    if self.active == HOME
                        && let Some(&id) = ids.first()
                    {
                        return self.update(Message::Select(id));
                    }
                    if let Some(i) = ids.iter().position(|id| *id == self.active) {
                        let j = if shortcut == Some(Cmd::Previous) {
                            i + ids.len() - 1
                        } else {
                            i + 1
                        };
                        return self.update(Message::Select(ids[j % ids.len()]));
                    }
                    return Task::none();
                }
                C::KeyK if ctrl && !mods.alt() && self.active == HOME => {
                    return self.update(Message::Search);
                }
                C::KeyT if ctrl && !mods.alt() && self.active == HOME => {
                    return self.update(Message::ShowTabMenu);
                }
                C::Escape if self.panel => return self.update(Message::Panel),
                C::Escape if self.full => {
                    return self.fullscreen();
                }
                C::Escape if self.active == HOME && !self.tabs.is_empty() => {
                    self.select(self.tabs.last().unwrap().id);
                    return Task::none();
                }
                C::Tab if self.active == HOME => {
                    return if mods.shift() {
                        operation::focus_previous()
                    } else {
                        operation::focus_next()
                    };
                }
                _ => {}
            }
        }
        // In normal mode winit supplies everyday text and editing shortcuts.
        // Leave shell accelerators with the host. Never suppress a key-up for
        // a physical key already held by the current guest.
        if !capture
            && down
            && ((mods.logo() && !(cfg!(target_os = "macos") && key == C::KeyV))
                || matches!(key, C::SuperLeft | C::SuperRight)
                || (!right_alt
                    && mods.alt()
                    && matches!(key, C::Tab | C::Escape | C::F4 | C::Space))
                || (mods.control() && key == C::Escape))
        {
            return Task::none();
        }
        let mapped = physical_scan.and_then(|scan| self.prefs.bindings.remap.get(&scan).copied());
        if down
            && mapped.is_none()
            && !right_alt
            && self.desktop_focused()
            && let Some(t) = self.active()
            && let Some(job) = t.paste_key(key, mods, repeat)
        {
            return job;
        }
        if self.focused
            && let Some(t) = self.current()
            && t.live()
            && let Some(scan) = physical_scan
        {
            // Keep the original mapping through key-up, even across preference changes.
            if down {
                let remote = mapped.unwrap_or(scan);
                if !repeat {
                    let held = t.keys.values().any(|&v| v == remote);
                    t.keys.insert(scan, remote);
                    if !held {
                        t.link.send(Input::Key(remote, true))
                    }
                } else if let Some(&code) = t.keys.get(&scan) {
                    t.link.send(Input::Key(code, true))
                }
            } else if let Some(remote) = t.keys.remove(&scan)
                && !t.keys.values().any(|&v| v == remote)
            {
                t.link.send(Input::Key(remote, false))
            }
        }
        Task::none()
    }

    fn cursor_for(&self, tab: &Tab) -> pointer::Cursor {
        use pointer::Cursor;
        if self.desk.mosaic.tile_drag.is_some() || tab.id != self.active || !self.desktop_focused()
        {
            return Cursor::Default;
        }
        match &tab.cursor {
            Cursor::Hidden if !self.prefs.allow_cursor_hide => Cursor::Default,
            cursor => cursor.clone(),
        }
    }

    fn desktop_focused(&self) -> bool {
        self.focused
            && !self.local_input()
            && self.confirm.is_none()
            && !self.switcher
            && !self.settings
            && self.active().is_some_and(Tab::live)
    }
    #[cfg(windows)]
    fn needs_shell_capture(&self) -> bool {
        #[cfg(feature = "test-desktop")]
        if (self.test.is_some() && !exercise::native_check::enabled()) || self.trial.is_some() {
            return false;
        }
        !cfg!(test) && self.capture && self.desktop_focused()
    }
    fn shell_unavailable(&self) -> bool {
        #[cfg(windows)]
        return self.needs_shell_capture() && !self.shell_capture;
        #[cfg(not(windows))]
        false
    }
    fn update(&mut self, msg: Message) -> Job {
        if let Message::Updates(action) = msg {
            return self.update_action(action);
        }
        if self.detached {
            if matches!(
                msg,
                Message::Search | Message::ShowTabMenu | Message::Switch
            ) {
                return Task::done(msg);
            }
            return self.route(msg);
        }
        let prefs_changed = matches!(
            &msg,
            Message::ToggleBar
                | Message::RestorePref
                | Message::History(history::Action::Toggle)
                | Message::ReconnectPref
                | Message::GraphicsPref
                | Message::Binding(_)
                | Message::SetLanguage(_)
                | Message::SetAppearance(_)
                | Message::AutoCheck
                | Message::ToggleCursorHide
                | Message::ChangeMode(_)
                | Message::Work(_)
        ) || matches!(&msg, Message::Child(_, m) if matches!(**m,
                Message::ToggleBar | Message::RestorePref | Message::ReconnectPref | Message::GraphicsPref | Message::Binding(_) | Message::ToggleCursorHide | Message::AutoCheck | Message::SetLanguage(_) | Message::SetAppearance(_)
        )) || (matches!(&msg, Message::System(Event::Keyboard(_), _))
            && self
                .windows
                .values()
                .chain(std::iter::once(&*self))
                .any(|w| w.settings && w.binding_editor != bindings::Edit::Closed));
        let poll = matches!(msg, Message::Poll);
        let track = matches!(
            msg,
            Message::ConfirmClose(_)
                | Message::Disconnect(_)
                | Message::ConfirmExit(true)
                | Message::AccountDone(_)
                | Message::Work(Action::OpenSpace(_) | Action::Submit)
        );
        let job = self.dispatch(msg);
        if poll || track {
            self.sync_history(track);
        }
        if poll {
            self.heartbeat(std::time::SystemTime::now());
            self.checkpoint(false);
        }
        self.sync_clipboard();
        self.sync_audio();
        self.sync_limits();
        if prefs_changed {
            for child in self.windows.values_mut() {
                child.prefs.clone_from(&self.prefs);
            }
        }
        #[cfg(windows)]
        self.sync_keyboard();
        if poll && let Some((_, _, channel)) = &self.clipboard_owner {
            if let Some((ticket, media)) = channel.take_media() {
                #[cfg(feature = "test-desktop")]
                if self.test.is_some() {
                    return job;
                }
                return Task::batch([
                    job,
                    Task::perform(
                        paste::publish(
                            channel.clone(),
                            ticket,
                            media,
                            self.clipboard_files.clone(),
                        ),
                        |()| Message::Poll,
                    ),
                ]);
            }
            let Some(mut text) = channel.take_incoming() else {
                return job;
            };
            #[cfg(feature = "test-desktop")]
            if let Some(test) = &mut self.test {
                test.copies.push(std::mem::take(&mut *text));
                return job;
            }
            return Task::batch([job, iced::clipboard::write(std::mem::take(&mut *text))]);
        }
        job
    }
    fn toggle_auto_check(&mut self) -> Job {
        self.prefs.auto_check = !self.prefs.auto_check;
        self.prefs_error = self.prefs.save().is_err();
        if self.prefs.auto_check {
            return self.refresh_status();
        }
        self.monitor.reset();
        Task::none()
    }
    fn route(&mut self, msg: Message) -> Job {
        use Message::*;
        #[cfg(feature = "test-desktop")]
        if matches!(msg, Trial) {
            return trial::tick(self);
        }
        #[cfg(feature = "test-desktop")]
        if self.trial.is_some()
            && !matches!(
                msg,
                System(Event::Window(_), _) | Poll | Maximized(_) | Exit | ConfirmExit(_)
            )
        {
            return Task::none();
        }
        #[cfg(feature = "test-desktop")]
        if let Test(step) = msg {
            return exercise::advance(self, step);
        }
        if let Scrolled(list, y) = msg {
            self.desk.offsets[list as usize] = y;
            return Task::none();
        }
        if let ExpirePaste(id, generation) = msg {
            if let Some(t) = self.tabs.iter().find(|t| t.id == id) {
                t.link.clip.expire(generation);
            }
            return Task::none();
        }
        if let Checked(generation, key, status) = msg {
            self.monitor.receive(generation, key, status);
            return Task::none();
        }
        if let AccountDone(result) = msg {
            return self.complete_account(result);
        }
        if self.account_busy
            && !matches!(
                msg,
                Poll | Exit
                    | ConfirmExit(_)
                    | Maximized(_)
                    | System(Event::Keyboard(_), _)
                    | System(
                        Event::Window(
                            window::Event::Rescaled(_)
                                | window::Event::Resized(_)
                                | window::Event::Focused
                                | window::Event::Unfocused
                                | window::Event::CloseRequested
                        ),
                        _
                    )
            )
        {
            return Task::none();
        }
        if self.history.panel.is_some()
            && !matches!(&msg, System(..) | History(_) | Poll | Maximized(_) | Exit)
        {
            return Task::none();
        }
        if self.desk.commands.is_some()
            && !matches!(&msg, System(..) | Commands(_) | Poll | Maximized(_) | Exit)
        {
            return Task::none();
        }
        if self.desk.tab_menu.is_some()
            && !matches!(
                &msg,
                System(..)
                    | Poll
                    | Maximized(_)
                    | Exit
                    | CloseTabMenu
                    | TabQuery(_)
                    | OpenNew
                    | Work(Action::Browse(_))
            )
        {
            return Task::none();
        }
        // The remote canvas and the catalog remain mounted. Only the modal
        // can handle input while editing a connection.
        if self.form_open
            && self.desk.dialog.is_none()
            && self.confirm.is_none()
            && !matches!(
                &msg,
                System(..)
                    | Poll
                    | Maximized(_)
                    | Exit
                    | HideForm
                    | Connect
                    | Save
                    | Host(_)
                    | User(_)
                    | Password(_)
                    | RememberPassword(_)
                    | Reuse(_)
                    | ForgetPassword
                    | Label(_)
                    | Choose(_)
                    | SetNla(_)
                    | FormClipboard(_)
                    | FormAudio(_)
                    | FormLimits(_)
                    | FormResolution(_)
                    | FormScaling(_)
                    | Dimension(..)
                    | FormMic(_)
                    | Template(_)
                    | Resources(_)
                    | Work(
                        Action::SetFolder(_)
                            | Action::FavoriteForm
                            | Action::Show(workspace::Dialog::Folder)
                    )
            )
        {
            return Task::none();
        }
        if self.desk.dialog.is_some()
            && !matches!(
                &msg,
                System(..)
                    | Work(
                        Action::Cancel
                            | Action::IncludeProfiles(_)
                            | Action::Submit
                            | Action::Name(_)
                            | Action::FilePath(_)
                            | Action::TransferTab(_)
                            | Action::ExportFormat(_)
                            | Action::ExportOne(_)
                            | Action::ExportAll
                            | Action::ExportDone(..)
                            | Action::PickFile
                            | Action::Picked(..)
                    )
                    | Sync(_)
                    | Poll
                    | Maximized(_)
                    | Exit
            )
        {
            return Task::none();
        }
        if self.desk.screen.is_some()
            && !matches!(&msg, System(..) | Screen(_) | Poll | Maximized(_) | Exit)
        {
            return Task::none();
        }
        if self.settings
            && !matches!(
                &msg,
                System(..)
                    | Screen(display::Action::Open)
                    | Settings
                    | RestorePref
                    | ReconnectPref
                    | GraphicsPref
                    | Binding(_)
                    | SetAppearance(_)
                    | SetLanguage(_)
                    | ToggleBar
                    | ToggleCursorHide
                    | AutoCheck
                    | CheckNow
                    | ChangeMode(_)
                    | Poll
                    | Maximized(_)
                    | Exit
            )
        {
            return Task::none();
        }
        // A text field under a modal may still emit submit or input messages.
        if self.switcher
            && !matches!(
                &msg,
                System(..) | Switch | Select(_) | OpenNew | Poll | Maximized(_) | Exit
            )
        {
            return Task::none();
        }
        if self.confirm.is_some()
            && !matches!(
                &msg,
                System(..) | ConfirmExit(_) | ConfirmClose(_) | Poll | Maximized(_)
            )
        {
            return Task::none();
        }
        if matches!(
            &msg,
            Choose(_)
                | FormClipboard(_)
                | FormAudio(_)
                | FormLimits(_)
                | FormResolution(_)
                | FormScaling(_)
                | Dimension(..)
        ) {
            self.reset_template()
        }
        match msg {
            Template(action) => return self.template_action(action),
            Resources(action) => return self.sharing(action),
            Sync(action) => return self.synchronize(action),
            Child(..) => unreachable!(),
            TabPress(tab) => self.begin_drag(tab),
            Transfer(tab) => return self.separate(tab, None),
            Updates(action) => return self.update_action(action),
            Work(action) => return self.work(action),
            System(e, id) => {
                self.window.get_or_insert(id);
                match e {
                    Event::Window(window::Event::Moved(position)) => {
                        self.placement.origin = Some(position)
                    }
                    Event::Window(window::Event::Opened { size, position }) => {
                        self.placement.origin = position;
                        self.size = size;
                        return window::scale_factor(id)
                            .map(move |s| System(Event::Window(window::Event::Rescaled(s)), id));
                    }
                    Event::Window(window::Event::Resized(size)) => {
                        self.minimized = size.width <= 0. || size.height <= 0.;
                        if self.minimized {
                            self.track_visibility();
                            return Task::none();
                        }
                        self.size = size;
                        if self.size.width >= workspace::BREAKPOINT {
                            self.desk.drawer = false;
                        }
                        if self.sidebar_width() == 0.
                            && !self.desk.drawer
                            && self.desk.field == Some(Field::Search)
                        {
                            self.desk.field = None;
                        }
                        self.schedule();
                        return frame::sync(id, self.full);
                    }
                    Event::Window(window::Event::Rescaled(scale)) => {
                        self.scale = scale;
                        self.schedule();
                        return frame::sync(id, self.full);
                    }
                    Event::Window(window::Event::FileDropped(path))
                        if !self.detached
                            && !self.settings
                            && self.desk.tab_menu.is_none()
                            && !self.form_open
                            && !self.switcher
                            && self.confirm.is_none()
                            && matches!(
                                self.desk.dialog,
                                None | Some(workspace::Dialog::Import)
                            ) =>
                    {
                        let _ = self.work(Action::Show(workspace::Dialog::Import));
                        return self.preview_import(path.display().to_string());
                    }
                    Event::Window(window::Event::Unfocused) => {
                        self.desk.mosaic.dragging = None;
                        self.desk.mosaic.tile_drag = None;
                        self.desk.tab_menu = None;
                        self.tools = false;
                        self.release();
                        self.focused = false;
                        self.right_alt = false;
                        if cfg!(windows) && self.full {
                            return frame::sync(id, true);
                        }
                    }
                    Event::Window(window::Event::Focused) => {
                        self.focused = true;
                        if cfg!(windows) && self.full {
                            return frame::sync(id, true);
                        }
                    }
                    Event::Window(window::Event::CloseRequested) => return self.update(Exit),
                    Event::Keyboard(k) => return self.key(k),
                    Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                        self.mosaic_pointer(self.placement.cursor, true);
                        if let Some(tab) = self.tab_at(self.placement.cursor) {
                            return self.route(TabPress(tab));
                        }
                    }
                    Event::Mouse(mouse::Event::CursorMoved { position })
                        if self.desk.mosaic.dragging.is_some()
                            || self.desk.mosaic.tile_drag.is_some() =>
                    {
                        self.mosaic_pointer(position, false);
                    }
                    Event::Mouse(mouse::Event::CursorMoved { position }) if self.full => {
                        let center = (position.x - self.size.width / 2.).abs()
                            <= workspace::EXIT_BUTTON_WIDTH / 2.;
                        if position.y <= 3. && (self.prefs.reveal || center) {
                            self.tools = true;
                        } else if self.prefs.reveal {
                            if position.y > 108. && !self.panel && !self.switcher {
                                self.tools = false;
                            }
                        } else if position.y > 46. || !center {
                            self.tools = false;
                        }
                    }
                    Event::Mouse(mouse::Event::CursorLeft) => {
                        self.tools = false;
                        if let Some(drag) = &mut self.desk.mosaic.tile_drag {
                            // A captured pointer can leave and return before release.
                            drag.moving = true;
                            drag.target = None;
                        }
                    }
                    Event::Mouse(mouse::Event::ButtonReleased(b)) => {
                        if b == mouse::Button::Left {
                            self.desk.mosaic.dragging = None;
                            if self.desk.mosaic.tile_drag.is_some() {
                                return self.finish_tile_drag();
                            }
                        }
                        if let Some(t) = self.current() {
                            let flag = match b {
                                mouse::Button::Left => 0x1000,
                                mouse::Button::Right => 0x2000,
                                mouse::Button::Middle => 0x4000,
                                _ => 0,
                            };
                            if t.buttons & flag != 0 {
                                t.pointer(Input::Mouse(flag, t.pointer.0, t.pointer.1))
                            }
                        }
                    }
                    _ => {}
                }
            }
            Minimize => {
                if let Some(id) = self.window {
                    return window::minimize(id, true);
                }
            }
            Resize(edge) => {
                if let Some(id) = self.window {
                    return window::drag_resize(id, edge);
                }
            }
            Drag if !self.full => {
                if let Some(id) = self.window {
                    return window::drag(id);
                }
            }
            Drag => {}
            Maximize if self.full => return self.fullscreen(),
            Maximize => {
                if let Some(id) = self.window {
                    return window::toggle_maximize(id).chain(frame::sync(id, false));
                }
            }
            Maximized(info) => {
                self.maximized = info.maximized;
                #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                {
                    self.placement.native_id = info.native_id;
                }
            }
            Exit => {
                self.leave_editor();
                self.desk.dialog = None;
                self.desk.sync.reset();
                self.settings = false;
                self.release();
                self.switcher = false;
                if self.all_tabs().all(|t| t.error.is_some()) {
                    self.finish_recovery();
                    self.finish_updates();
                    return iced::exit();
                }
                self.confirm = Some(HOME)
            }
            ConfirmExit(ok) => {
                self.confirm = None;
                if ok {
                    self.finish_recovery();
                    self.tabs.clear();
                    self.windows.clear();
                    self.finish_updates();
                    return iced::exit();
                }
            }
            Host(value) => {
                if self.form.server != value {
                    self.form.microphone = false;
                    self.form.server = value;
                    self.change_account(false);
                }
            }
            User(value) => {
                if self.form.username != value {
                    self.form.microphone = false;
                    self.form.username = value;
                    self.change_account(false);
                }
            }
            Reuse(source) => self.choose_source(source),
            Password(value) => {
                self.reuse = None;
                self.secret = Zeroizing::new(value);
                self.feedback = None;
            }
            RememberPassword(on) => {
                self.remember_password = on;
                self.feedback = None;
            }
            ForgetPassword => return self.submit_account(accounts::Intent::Forget),
            AccountDone(_) => unreachable!(),
            Label(value) => self.form.name = value,
            Filter(value) => {
                self.filter = value;
                return self.reset_profile_scroll();
            }
            Access(method) if self.form_open && !self.account_busy => {
                if method != self.form.route.method {
                    self.form.route = access::Route {
                        method,
                        ..Default::default()
                    };
                    if method == access::Method::Gateway {
                        self.form.engine = Engine::FreeRDP;
                        self.form.nla = true;
                        self.form.follow_folder = false;
                    }
                    self.form.microphone = false;
                    self.change_account(false);
                }
            }
            Via(text) if self.form_open && !self.account_busy && !self.form.route.direct() => {
                if self.form.route.via != text {
                    self.form.route.via = text;
                    self.form.microphone = false;
                    self.change_account(false);
                }
            }
            Via(_) | Access(_) => {}
            Choose(engine) => {
                if engine != Engine::FreeRDP {
                    self.form.sharing = Default::default();
                    self.form.all_screens = false;
                }
                self.form.engine = engine;
            }
            FormAudio(mode) => self.form.audio = mode,
            FormLimits(limits) => self.form.limits = limits,
            FormResolution(choice) => self.choose_size(choice),
            FormScaling(mode) => {
                if let Some(r) = &mut self.form.resolution {
                    *r = r.scaled(mode);
                }
            }
            Screen(action) => return self.screen_action(action),
            Dimension(index, value) => {
                if value.len() <= 4
                    && value.bytes().all(|b| b.is_ascii_digit())
                    && let Some(field) = self
                        .desk
                        .custom_size
                        .as_mut()
                        .and_then(|dims| dims.get_mut(index))
                {
                    *field = value;
                }
            }
            SessionLimits(id, limits) => {
                if let Some(tab) = self.current().filter(|tab| tab.id == id && tab.live()) {
                    tab.profile.limits = limits;
                }
            }
            AllScreens(enabled) => {
                self.form.all_screens = enabled && self.form.engine == Engine::FreeRDP;
                if self.form.all_screens {
                    self.form.resolution = None;
                    self.form.force_adaptive = false;
                    self.desk.custom_size = None;
                }
            }
            FormMic(enabled) => self.form.microphone = enabled,
            SessionAudio(id, mode) => {
                if let Some(tab) = self.current().filter(|tab| tab.id == id && tab.live()) {
                    tab.profile.audio = mode;
                }
            }
            FormClipboard(direction) => self.form.clipboard = direction,
            SessionClipboard(id, direction) => {
                if let Some(tab) = self.current().filter(|tab| tab.id == id && tab.live()) {
                    tab.profile.clipboard = direction;
                }
            }
            SetNla(nla) => {
                if self.form.nla != nla {
                    self.form.nla = nla;
                    self.change_account(true);
                }
            }
            Search => return self.work(Action::Focus(Field::Search)),
            Commands(action) => return self.commands(action),
            Media(id, action) => self.capture_session(id, action),
            History(action) => return self.history_action(action),
            ShowTabMenu => {
                self.release();
                self.leave_editor();
                self.tab_search(String::new());
                return operation::focus("tab-query");
            }
            TabQuery(query) => {
                if self.desk.tab_menu.is_some() {
                    self.tab_search(query);
                    return operation::snap_to(
                        "tab-results",
                        iced::widget::scrollable::RelativeOffset::START,
                    );
                }
            }
            CloseTabMenu => self.desk.tab_menu = None,
            OpenNew => return self.open_form(blank(), None),
            HideForm => self.close_form(),
            Switch => {
                self.leave_editor();
                self.release();
                self.switch_focus = self
                    .tabs
                    .iter()
                    .position(|t| t.id == self.active)
                    .unwrap_or(0);
                self.switcher = !self.switcher
            }
            Select(id) => {
                if let Some((window, _)) = self.windows.iter().find(|(_, w)| w.active == id) {
                    self.switcher = false;
                    self.desk.field = None;
                    return windows::focus(*window);
                }
                if id != HOME {
                    self.desk.layout = Layout::Single;
                }
                self.select(id);
                if id == HOME && self.full {
                    return self.fullscreen();
                }
            }
            Open(idx) => {
                if let Some(p) = self.saved.get(idx) {
                    return self.open_form(p.clone(), Some(idx));
                }
            }
            Favorite(idx) => {
                let mut list = self.saved.clone();
                if let Some(p) = list.get_mut(idx) {
                    p.favorite = !p.favorite;
                    self.save(list);
                }
            }

            Connect => return self.submit_account(accounts::Intent::Connect),
            Save => return self.submit_account(accounts::Intent::Save),
            Edit(id) => {
                if let Some(t) = self.tabs.iter().find(|t| t.id == id) {
                    let mut p = t.profile.clone();
                    let idx = self.saved.iter().position(|s| {
                        s.target() == p.target()
                            && s.name == p.name
                            && s.username == p.username
                            && s.nla == p.nla
                    });
                    if t.error.is_some() {
                        let job = self.open_form(p, idx);
                        self.desk.retry_slot = Some(id);
                        return job;
                    } else {
                        p.engine = if p.engine == Engine::FreeRDP {
                            Engine::IronRDP
                        } else {
                            Engine::FreeRDP
                        };
                    }
                    return self.open_form(p, idx);
                }
            }
            Poll => self.poll(),
            Disconnect(id) => {
                if self.tabs.iter().any(|t| t.id == id && t.live()) {
                    self.release();
                    self.confirm = Some(id)
                } else {
                    self.dismiss(id)
                }
            }
            ConfirmClose(ok) => {
                if let Some(id) = self.confirm.take()
                    && ok
                {
                    self.dismiss(id)
                }
            }
            RememberCertificate(id, checked) => {
                if let Some(t) = self.current()
                    && t.id == id
                    && let Some(challenge) = t.cert.as_mut()
                {
                    challenge.remember = checked;
                }
            }
            Trust(id, yes) => {
                if let Some(t) = self.current()
                    && t.id == id
                    && let Some(mut challenge) = t.cert.take()
                {
                    if yes && challenge.remember && challenge.save(&t.profile).is_err() {
                        challenge.error = Some(
                            "No se pudo guardar la huella. Cancela o desmarca la casilla para aceptar una sola vez.",
                        );
                        t.cert = Some(challenge);
                        return Task::none();
                    }
                    let _ = challenge.reply.try_send(yes);
                    if !yes {
                        self.dismiss(id)
                    }
                }
            }
            Scrolled(..) | ExpirePaste(..) => unreachable!(),
            PasteHost => {
                if self.desktop_focused()
                    && let Some(t) = self.active()
                    && t.profile.clipboard.sends()
                {
                    t.link.clip.cancel();
                    return t
                        .paste_key(keyboard::key::Code::KeyV, keyboard::Modifiers::CTRL, false)
                        .unwrap_or_else(Task::none);
                }
            }
            PasteLoaded(id, generation, result) => {
                if self.desktop_focused()
                    && let Some(t) = self.active()
                    && t.id == id
                {
                    return t.paste_loaded(generation, result);
                }
            }
            PasteRead(id, generation, text) => {
                if self.desktop_focused()
                    && let Some(t) = self.active()
                    && t.id == id
                {
                    return t.paste_read(generation, text.as_ref().map(|s| s.as_str()));
                }
            }
            LocalKeyboard => {
                self.leave_editor();
                if self.active().is_some_and(Tab::live) {
                    self.release();
                    self.capture = !self.capture;
                }
            }
            Panel => {
                self.leave_editor();
                self.release();
                self.panel = !self.panel;
                self.schedule();
                self.switcher = false;
            }
            Binding(edit) => self.edit_binding(edit),
            Settings => {
                self.updates.open = false;
                self.binding_editor = bindings::Edit::Closed;
                self.leave_editor();
                self.release();
                self.tools = false;
                self.settings = !self.settings;
            }
            SetLanguage(_) | SetAppearance(_) => {
                match msg {
                    SetLanguage(value) => self.prefs.language = value,
                    SetAppearance(value) => self.prefs.appearance = value,
                    _ => unreachable!(),
                }
                locale::apply(self.prefs.language, self.prefs.appearance);
                self.prefs_error = self.prefs.save().is_err();
            }
            RestorePref => self.toggle_restore(),
            ReconnectPref | GraphicsPref => {
                if matches!(msg, ReconnectPref) {
                    self.prefs.disable_reconnect = !self.prefs.disable_reconnect
                } else {
                    self.prefs.classic_graphics = !self.prefs.classic_graphics
                }
                self.prefs_error = self.prefs.save().is_err();
            }
            ToggleCursorHide => {
                self.prefs.allow_cursor_hide = !self.prefs.allow_cursor_hide;
                self.prefs_error = self.prefs.save().is_err();
            }
            AutoCheck => return self.toggle_auto_check(),
            CheckNow => return self.refresh_status(),
            Checked(..) => unreachable!(),
            ToggleBar | ChangeMode(_) => {
                if let ChangeMode(mode) = msg {
                    if let Some(t) = self.current() {
                        if mode == Mode::Adaptive {
                            t.set_display(None);
                        } else if let Ok(r) =
                            display::Resolution::new(t.size[0] as u16, t.size[1] as u16, false)
                        {
                            t.set_display(Some(r.scaled(mode)));
                        }
                        self.schedule();
                    } else {
                        self.prefs.mode = mode
                    }
                } else {
                    self.prefs.reveal = !self.prefs.reveal;
                    self.tools = false;
                }
                self.prefs_error = self.prefs.save().is_err();
            }
            Full => {
                self.leave_editor();
                return self.fullscreen();
            }
            SendCad => {
                if let Some(t) = self.current()
                    && t.live()
                {
                    t.release();
                    for (scan, down) in [
                        (29, true),
                        (56, true),
                        (0x153, true),
                        (0x153, false),
                        (56, false),
                        (29, false),
                    ] {
                        t.link.send(Input::Key(scan, down))
                    }
                }
            }
            Pointer(id, ev) => {
                let press = matches!(ev, Input::Mouse(flags,..) if flags & 0x8000 !=0);
                if self.placement.drag.is_some()
                    || self.desk.mosaic.dragging.is_some()
                    || self.desk.mosaic.tile_drag.is_some()
                {
                    return Task::none();
                }
                if press
                    && (self.active == id || self.in_mosaic(id))
                    && (self.active != id || self.local_input())
                    && self.tabs.iter().any(|t| t.id == id && t.live())
                {
                    self.select(id);
                }
                if !self.local_input()
                    && self.confirm.is_none()
                    && !self.switcher
                    && let Some(t) = self.current()
                    && t.id == id
                    && t.live()
                {
                    t.pointer(ev)
                }
            }
            #[cfg(feature = "test-desktop")]
            Test(_) | Trial => unreachable!(),
        }
        Task::none()
    }
    fn view(&self) -> Element<'_, Message> {
        let body = ui::view(self);
        if self.full || self.maximized {
            body
        } else {
            ui::resizable(frame::rounded(body))
        }
    }
}

fn main() -> iced::Result {
    match updates::install::entry() {
        Ok(true) => return Ok(()),
        Ok(false) => {}
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1)
        }
    }
    #[cfg(all(target_os = "linux", feature = "test-desktop", not(test)))]
    if std::env::args().any(|v| v == "--xrdp-lab") {
        if let Err(error) = xrdp_lab::run() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return Ok(());
    }
    #[cfg(feature = "test-desktop")]
    if std::env::args().any(|v| v == "--windows-lab") {
        if let Err(error) = windows_lab::run() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return Ok(());
    }
    #[cfg(all(windows, feature = "test-desktop"))]
    if std::env::args().any(|v| v == "--memory-servers") {
        exercise::memory_servers();
        return Ok(());
    }
    #[cfg(windows)]
    if let Err(error) = identity::identify_process() {
        eprintln!("AppUserModelID: {error}");
    }
    let preferred = match std::env::consts::OS {
        "windows" => Some("dx12"),
        #[cfg(target_os = "linux")]
        "linux" => Some(linux_graphics::backend()),
        "macos" => Some("metal"),
        _ => None,
    }
    .filter(|_| {
        std::env::var_os("WGPU_BACKEND").is_none()
            && std::env::var_os("ZRC_AUTO_GRAPHICS").is_none()
    });
    if let Some(backend) = preferred {
        // SAFETY: single-threaded startup, before Iced or any executor.
        unsafe {
            std::env::set_var("WGPU_BACKEND", backend);
        }
    }
    let result = iced::daemon(App::start, App::update, App::window_view)
        .title(App::title)
        .subscription(App::subscription)
        .theme(|app: &App, _| match app.prefs.appearance {
            Appearance::Dark => iced::Theme::Dark,
            Appearance::Light => iced::Theme::Light,
        })
        .style(|_, _| iced::theme::Style {
            background_color: ui::colors().bg,
            text_color: ui::colors().text,
        })
        .settings(iced::Settings {
            id: Some(identity::ID.into()),
            default_text_size: iced::Pixels(14.),
            default_font: ui::NORMAL,
            ..Default::default()
        })
        .run();
    #[cfg(windows)]
    shortcuts::capture(false);
    // winit cannot create another event loop in this process. Retry only
    // compositor creation, once, with the full set of platform backends.
    if preferred.is_some()
        && matches!(result, Err(iced::Error::GraphicsCreationFailed(_)))
        && let Ok(path) = std::env::current_exe()
        && let Ok(status) = std::process::Command::new(path)
            .args(std::env::args_os().skip(1))
            .env_remove("WGPU_BACKEND")
            .env("ZRC_AUTO_GRAPHICS", "1")
            .status()
        && status.success()
    {
        return Ok(());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn server_addresses() {
        let parse = |s: &str| {
            Profile {
                server: s.into(),
                ..Profile::default()
            }
            .address()
        };
        assert_eq!(parse("work").unwrap(), ("work".into(), 3389));
        assert_eq!(parse("10.10.10.1:3390").unwrap().1, 3390);
        assert_eq!(parse("[::1]:3393").unwrap(), ("::1".into(), 3393));
        for bad in [
            "",
            ":3389",
            "a:0",
            "rdp://host",
            "a:65536",
            "x@y",
            "a:no",
            "a b",
        ] {
            assert!(parse(bad).is_err())
        }
    }
    #[test]
    fn aspect_ratio_and_stretch() {
        let b = Size::new(1920., 1080.);
        assert_eq!(screen::fit(b, [800, 600], false), Size::new(1440., 1080.));
        assert_eq!(screen::fit(b, [800, 600], true), b);
    }
    #[test]
    fn bounds_before_copy() {
        let mut f = screen::Frame::default();
        for bad in [
            [0, 0, 0, 1],
            [799, 599, 2, 1],
            [2, 2, u32::MAX, 2],
            [1, 600, 1, 1],
        ] {
            assert!(f.patch([800, 600], bad, |_, _| panic!()).is_err())
        }
    }
    #[test]
    fn distinct_modifiers() {
        use keyboard::key::Code::*;
        assert_eq!(keys::scan(AltRight), Some(0x138));
        assert_eq!(keys::scan(AltLeft), Some(0x38));
        assert_eq!(keys::scan(KeyN), Some(0x31));
        assert_eq!(keys::scan(ControlRight), Some(0x11d));
    }
    #[test]
    fn no_secrets_in_profile_or_log() {
        let json = serde_json::to_string(&Profile::default()).unwrap();
        assert!(!json.contains("password"));
        assert!(!format!("{:?}", Message::Password("dummy".into())).contains("dummy"));
    }

    // Explicit test endpoint only. No input events or credentials, no images saved.
    #[test]
    #[ignore]
    fn login_screen() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let server = std::env::var("ZRC_TEST_ENDPOINT").unwrap();
        let digest = std::env::var("ZRC_TEST_PIN").unwrap();
        let hash =
            std::array::from_fn(|i| u8::from_str_radix(&digest[2 * i..2 * i + 2], 16).unwrap());
        for engine in [Engine::FreeRDP, Engine::IronRDP] {
            let link = session::start(
                Profile {
                    server: server.clone(),
                    engine,
                    ..Profile::default()
                },
                Zeroizing::default(),
                (1280, 720),
                Some(hash),
            );
            let start = std::time::Instant::now();
            loop {
                if let Ok(Notice::End(err)) = link.notices.try_recv() {
                    panic!("{engine} {err}")
                }
                let image = link.frame.lock().unwrap();
                if image.serial > 0 {
                    println!(
                        "{engine} {:?} first update after {} ms",
                        image.size,
                        start.elapsed().as_millis()
                    );
                    break;
                }
                drop(image);
                assert!(start.elapsed() < Duration::from_secs(15));
                std::thread::sleep(Duration::from_millis(10));
            }
            if std::env::var_os("ZRC_TEST_RESIZE").is_some() {
                std::thread::sleep(Duration::from_millis(800));
                let at = std::time::Instant::now();
                link.send(Input::Resize(1440, 900));
                while at.elapsed() < Duration::from_secs(5) {
                    if link.frame.lock().unwrap().size == [1440, 900] {
                        break;
                    }
                    match link.notices.try_recv() {
                        Ok(Notice::End(_)) => {
                            println!("{engine} ended");
                            break;
                        }
                        Ok(Notice::Fallback) => {
                            println!("{engine} fallback");
                            break;
                        }
                        _ => {}
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                println!(
                    "{engine} resize {:?} after {} ms",
                    link.frame.lock().unwrap().size,
                    at.elapsed().as_millis()
                );
            }
            drop(link);
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}
