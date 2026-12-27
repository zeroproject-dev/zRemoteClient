//! One application and event loop. Each independent window hosts one existing
//! Tab. Its Link (including the worker, clipboard and framebuffer) never changes.
use super::*;
use iced::{Point, Rectangle};

#[derive(Default)]
pub(super) struct Placement {
    pub origin: Option<Point>,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub native_id: isize,
    pub cursor: Point,
    outside: bool,
    pub drag: Option<Drag>,
}

pub(super) struct Drag {
    tab: u64,
    start: Point,
    moving: bool,
}

pub(super) fn settings() -> window::Settings {
    window::Settings {
        #[cfg(target_os = "linux")]
        platform_specific: window::settings::PlatformSpecific {
            application_id: identity::ID.into(),
            ..Default::default()
        },
        icon: Some(
            window::icon::from_rgba(
                include_bytes!(concat!(env!("OUT_DIR"), "/window.rgba")).to_vec(),
                128,
                128,
            )
            .expect("Invalid window icon"),
        ),
        size: Size::new(1344., 840.),
        min_size: Some(Size::new(780., 540.)),
        decorations: false,
        transparent: !cfg!(windows),
        exit_on_close_request: false,
        position: window::Position::Centered,
        ..Default::default()
    }
}

pub fn focus(id: window::Id) -> Job {
    // winit's force_window_active sends a synthetic Alt press/release on
    // Windows. That can reach the RDP session while returning from a child.
    #[cfg(windows)]
    return window::run(id, |w| {
        use window::raw_window_handle::RawWindowHandle;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
        };
        if let Ok(h) = w.window_handle()
            && let RawWindowHandle::Win32(raw) = h.as_raw()
        {
            let hwnd = raw.hwnd.get() as _;
            unsafe {
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                SetForegroundWindow(hwnd);
            }
        }
    })
    .discard();
    #[cfg(not(windows))]
    window::minimize(id, false).chain(window::gain_focus(id))
}

fn initial_fit(size: Size, monitor: Size) -> Option<Size> {
    if monitor.width <= 0. || monitor.height <= 0. {
        return None;
    }
    let fit = Size::new(
        size.width.min((monitor.width - 32.).max(780.)),
        size.height.min((monitor.height - 64.).max(540.)),
    );
    (fit != size).then_some(fit)
}

#[test]
fn initial_window_fits_one_logical_monitor() {
    let size = settings().size;
    assert_eq!(
        initial_fit(size, Size::new(1024., 768.)),
        Some(Size::new(992., 704.))
    );
    assert_eq!(
        initial_fit(size, Size::new(768., 540.)),
        Some(Size::new(780., 540.))
    );
    assert_eq!(initial_fit(size, Size::new(1920., 1080.)), None);
    assert_eq!(initial_fit(size, Size::ZERO), None);
}

fn child_message(id: window::Id, message: Message) -> Message {
    Message::Child(id, Box::new(message))
}

impl App {
    pub fn start() -> (Self, Job) {
        let (mut app, startup) = Self::boot();
        let mut config = settings();
        let last = app.previous_session(&mut config);
        let initial_size = config.size;
        let fresh = last.is_none();
        let (id, open) = window::open(config);
        app.window = Some(id);
        let launch = match last {
            Some(snapshot) => app.restore_session(snapshot),
            None => crate::cli::launch(&mut app),
        };
        // On small screens winit can place the right edge (including the
        // close button) off the primary monitor. Use logical pixels so HiDPI
        // and a second adjacent display do not inflate the available space.
        let fit = if fresh && !app.full {
            window::monitor_size(id).then(move |monitor| {
                if let Some(available) = monitor
                    && let Some(size) = initial_fit(initial_size, available)
                {
                    return window::resize(id, size);
                }
                Task::none()
            })
        } else {
            Task::none()
        };
        (
            app,
            open.discard().chain(Task::batch([startup, launch, fit])),
        )
    }

    pub fn title(&self, id: window::Id) -> String {
        self.windows.get(&id).and_then(App::active).map_or_else(
            || identity::PRODUCT.into(),
            |t| format!("{} · {}", t.profile.name, identity::PRODUCT),
        )
    }

    pub fn window_view(&self, id: window::Id) -> Element<'_, Message> {
        if self.window == Some(id) {
            self.view()
        } else if let Some(child) = self.windows.get(&id) {
            child.view().map(move |m| child_message(id, m))
        } else {
            // The native close command may still be queued.
            iced::widget::space().into()
        }
    }

    pub fn all_tabs(&self) -> impl Iterator<Item = &Tab> {
        self.tabs
            .iter()
            .chain(self.windows.values().flat_map(|w| &w.tabs))
    }

    pub fn dragging(&self) -> bool {
        self.placement.drag.as_ref().is_some_and(|d| d.moving)
    }

    pub fn begin_drag(&mut self, tab: u64) {
        if self.tabs.iter().any(|t| t.id == tab) {
            self.release();
            self.placement.drag = Some(Drag {
                tab,
                start: self.placement.cursor,
                moving: false,
            });
        }
    }

    // Keep coordinates relative to the captured window until release. winit
    // reports negative/out-of-bounds positions during a mouse grab.
    fn track(&mut self, event: &Event) -> Option<Drag> {
        let p = &mut self.placement;
        match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                p.cursor = *position;
                p.outside = !Rectangle::with_size(self.size).contains(*position);
                if let Some(drag) = &mut p.drag {
                    drag.moving |= drag.start.distance(*position) >= 6.;
                }
            }
            Event::Mouse(mouse::Event::CursorLeft) => p.outside = true,
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                return p.drag.take();
            }
            Event::Window(window::Event::Unfocused) => p.drag = None,
            _ => {}
        }
        None
    }

    fn desktop_point(&self) -> Option<Point> {
        let origin = self.placement.origin?;
        let p = self.placement.cursor;
        Some(Point::new(
            (origin.x + p.x) * self.scale,
            (origin.y + p.y) * self.scale,
        ))
    }

    fn accepts_drop(&self, source: &App) -> bool {
        if !source.placement.outside {
            return false;
        }
        let (Some(p), Some(at)) = (source.desktop_point(), self.placement.origin) else {
            // Some compositors (Wayland) hide global positions. The return
            // button and closing the independent window work there too.
            return false;
        };
        Rectangle::with_size(self.size)
            .contains(Point::new(p.x / self.scale - at.x, p.y / self.scale - at.y))
    }

    fn receive_tab(&mut self, tab: Tab, capture: bool) {
        if let Ok(mut frame) = tab.link.frame.lock() {
            frame.repaint();
        }
        let id = tab.id;
        // IDs increase in opening order, even across multiple detachments.
        let pos = self.tabs.partition_point(|t| t.id < id);
        self.tabs.insert(pos, tab);
        if !self.local_input() && !self.settings && self.confirm.is_none() && !self.switcher {
            self.capture = capture;
            self.desk.layout = Layout::Single;
            self.select(id);
        } else {
            self.schedule();
        }
        wake();
    }

    pub fn separate(&mut self, tab: u64, at: Option<Point>) -> Job {
        if self.detached {
            return Task::none();
        }
        let capture = self.capture;
        let Some(tab) = self.take_tab(tab) else {
            return Task::none();
        };
        let mut config = settings();
        config.size = Size::new(
            self.size.width.clamp(780., 1100.),
            self.size.height.clamp(540., 740.),
        );
        if let Some(point) = at {
            config.position = drop_position(point, config.size, self.scale);
        }
        let mut child = Self::empty(self.prefs.clone());
        child.size = config.size;
        child.focused = false;
        child.detached = true;
        child.receive_tab(tab, capture);
        let (id, open) = window::open(config);
        child.window = Some(id);
        self.windows.insert(id, child);
        let leave_full = if self.full && self.tabs.is_empty() {
            self.fullscreen()
        } else {
            Task::none()
        };
        leave_full.chain(open.discard())
    }

    pub(crate) fn rejoin(&mut self, id: window::Id) -> Job {
        let Some(mut child) = self.windows.remove(&id) else {
            return Task::none();
        };
        let capture = child.capture;
        if let Some(tab) = child.take_tab(child.active) {
            self.receive_tab(tab, capture);
        }
        self.window
            .map_or_else(Task::none, focus)
            .chain(window::close(id))
    }

    pub fn dispatch(&mut self, msg: Message) -> Job {
        use Message::*;
        match msg {
            Child(id, m) => return self.child_event(id, *m),
            System(ref e, id) => {
                if self.window.is_some_and(|root| root != id) {
                    return self.child_event(id, msg);
                }
                if let Some(drag) = self.track(e) {
                    if self.placement.outside {
                        return self.separate(drag.tab, self.desktop_point());
                    }
                    if !drag.moving {
                        return self.route(Select(drag.tab));
                    }
                }
            }
            Poll => {
                #[cfg(target_os = "macos")]
                crate::monitors::snapshot();
                for child in self.windows.values_mut() {
                    child.poll();
                }
            }
            _ => {}
        }
        self.route(msg)
    }

    fn child_event(&mut self, id: window::Id, msg: Message) -> Job {
        use Message::*;
        let Some(child) = self.windows.get_mut(&id) else {
            // Never route a late callback from a closed view to another session.
            return Task::none();
        };
        match msg {
            Exit
            | System(Event::Window(window::Event::CloseRequested | window::Event::Closed), _) => {
                return self.rejoin(id);
            }
            Transfer(tab) if tab == child.active => return self.rejoin(id),
            Edit(tab) => {
                let restore = self.rejoin(id);
                return restore.chain(self.update(Edit(tab)));
            }
            Search | ShowTabMenu | Switch => {
                let raise = self.window.map_or_else(Task::none, focus);
                return raise.chain(self.update(msg));
            }
            Screen(crate::display::Action::Apply) => return self.apply_screen(Some(id)),
            RestorePref => {
                self.toggle_restore();
                return Task::none();
            }
            AutoCheck => return self.toggle_auto_check(),
            System(ref event, _) => {
                if let Some(drag) = child.track(event) {
                    if self.accepts_drop(&self.windows[&id]) {
                        return self.rejoin(id);
                    }
                    if !drag.moving {
                        return Task::none();
                    }
                }
            }
            _ => {}
        }
        let child = self.windows.get_mut(&id).unwrap();
        let prefs_changed = matches!(
            msg,
            ToggleBar
                | ReconnectPref
                | GraphicsPref
                | Binding(_)
                | ToggleCursorHide
                | SetLanguage(_)
                | SetAppearance(_)
        ) || (child.settings && matches!(&msg, System(Event::Keyboard(_), _)));
        let task = child.route(msg).map(move |m| child_message(id, m));
        if prefs_changed {
            self.prefs = child.prefs.clone();
        }
        if child.tabs.is_empty() {
            self.windows.remove(&id);
            return window::close(id);
        }
        task
    }

    #[cfg(windows)]
    pub fn sync_keyboard(&mut self) {
        #[cfg(feature = "test-desktop")]
        let skip =
            (self.test.is_some() && !exercise::native_check::enabled()) || self.trial.is_some();
        #[cfg(not(feature = "test-desktop"))]
        let skip = false;
        let active = if let Some(child) = self.windows.values_mut().find(|w| w.focused) {
            child
        } else {
            self
        };
        if !active.focused || active.placement.native_id == 0 {
            shortcuts::capture(false);
            active.shell_capture = false;
            return;
        }
        shortcuts::window(active.placement.native_id as _);
        active.shell_capture = shortcuts::capture(!skip && active.needs_shell_capture());
    }
}

pub(super) fn drop_position(point: Point, size: Size, scale: f32) -> window::Position {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::POINT,
            Graphics::Gdi::{
                GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
            },
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let p = POINT {
            x: point.x as i32,
            y: point.y as i32,
        };
        // Keep the title bar reachable at the edges of any monitor, including
        // those to the left or above the primary display.
        unsafe {
            let monitor = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(monitor, &mut info) != 0 {
                let r = info.rcWork;
                let x = (point.x / scale - 90.)
                    .min(r.right as f32 / scale - size.width)
                    .max(r.left as f32 / scale);
                let y = (point.y / scale - 20.)
                    .min(r.bottom as f32 / scale - size.height)
                    .max(r.top as f32 / scale);
                return window::Position::Specific(Point::new(x, y));
            }
        }
    }
    let _ = (point, size, scale);
    window::Position::Centered
}
