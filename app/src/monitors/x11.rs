//! X11 only. EWMH expects the original Xinerama indices, while RDP uses
//! signed positions relative to the primary monitor, primary first.
use super::{Layout, Screen};
use std::time::{Duration, Instant};
use x11rb::{
    connection::Connection,
    protocol::{
        randr, xinerama,
        xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask},
    },
    rust_connection::RustConnection,
};

#[derive(Clone, Debug, Eq, PartialEq)]
struct Snapshot {
    screens: Vec<Screen>,
    primary: usize,
}
impl Snapshot {
    fn relative(&self) -> Vec<Screen> {
        let origin = self.screens[self.primary];
        self.screens
            .iter()
            .map(|s| Screen {
                x: s.x - origin.x,
                y: s.y - origin.y,
                ..*s
            })
            .collect()
    }
    fn edges(&self) -> [u32; 4] {
        let select = |key: fn(&Screen) -> i32| {
            self.screens
                .iter()
                .enumerate()
                .min_by_key(|(_, s)| key(s))
                .map_or(0, |(i, _)| i as u32)
        };
        [
            select(|s| s.y),
            select(|s| -s.y - s.height),
            select(|s| s.x),
            select(|s| -s.x - s.width),
        ]
    }
    fn monitor_at(&self, x: i32, y: i32) -> u32 {
        self.screens
            .iter()
            .position(|r| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)
            .unwrap_or(self.primary) as u32
    }
}

struct Display {
    conn: RustConnection,
    root: u32,
    atom: u32,
}
impl Display {
    fn open() -> Option<Self> {
        // Never treat XWayland's root as a controllable Wayland desktop.
        std::env::var_os("DISPLAY")?;
        if ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
            .iter()
            .any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()))
            || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"))
        {
            return None;
        }
        let (conn, index) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots.get(index)?.root;
        let atom = conn
            .intern_atom(true, b"_NET_WM_FULLSCREEN_MONITORS")
            .ok()?
            .reply()
            .ok()?
            .atom;
        let supported = conn
            .intern_atom(true, b"_NET_SUPPORTED")
            .ok()?
            .reply()
            .ok()?
            .atom;
        if atom == 0
            || supported == 0
            || !conn
                .get_property(false, root, supported, AtomEnum::ATOM, 0, 4096)
                .ok()?
                .reply()
                .ok()?
                .value32()?
                .any(|x| x == atom)
            || xinerama::is_active(&conn).ok()?.reply().ok()?.state == 0
        {
            return None;
        }
        Some(Self { conn, root, atom })
    }
    fn snapshot(&self) -> Option<Snapshot> {
        let raw = xinerama::query_screens(&self.conn)
            .ok()?
            .reply()
            .ok()?
            .screen_info;
        if !(1..=16).contains(&raw.len()) {
            return None;
        }
        let screens: Vec<_> = raw
            .into_iter()
            .map(|r| Screen {
                x: i32::from(r.x_org),
                y: i32::from(r.y_org),
                width: i32::from(r.width),
                height: i32::from(r.height),
            })
            .collect();
        // Older servers have Xinerama but no RandR 1.5 primary designation.
        let primary = randr::get_monitors(&self.conn, self.root, true)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .and_then(|reply| reply.monitors.into_iter().find(|m| m.primary))
            .and_then(|p| {
                screens
                    .iter()
                    .position(|s| s.x == i32::from(p.x) && s.y == i32::from(p.y))
            })
            .unwrap_or(0);
        Some(Snapshot { screens, primary })
    }
    fn send(&self, window: u32, edges: [u32; 4]) -> Option<()> {
        let event = ClientMessageEvent::new(
            32,
            window,
            self.atom,
            [edges[0], edges[1], edges[2], edges[3], 1],
        );
        self.conn
            .send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                event,
            )
            .ok()?
            .check()
            .ok()
    }
    fn previous(&self, window: u32, layout: &Snapshot) -> [u32; 4] {
        let original = self
            .conn
            .get_property(false, window, self.atom, AtomEnum::CARDINAL, 0, 4)
            .ok()
            .and_then(|r| r.reply().ok())
            .and_then(|r| r.value32()?.collect::<Vec<_>>().try_into().ok());
        original.unwrap_or_else(|| {
            let at = self
                .conn
                .translate_coordinates(window, self.root, 0, 0)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|p| layout.monitor_at(i32::from(p.dst_x), i32::from(p.dst_y)))
                .unwrap_or(layout.primary as u32);
            [at; 4]
        })
    }
}

// Reuse the X connection for the lifetime of the calling UI/session thread.
// Request no events or root-window changes other than the EWMH client message.
thread_local! {
    static X:Option<Display>=Display::open();
}
fn access<T>(read: impl FnOnce(&Display) -> Option<T>) -> Option<T> {
    X.with(|x| read(x.as_ref()?))
}
pub(super) fn available() -> bool {
    X.with(Option::is_some)
}
pub(super) fn screens() -> Option<Vec<Screen>> {
    access(|x| Some(x.snapshot()?.relative()))
}

pub struct Restore {
    previous: [u32; 4],
    current: Snapshot,
    pending: Option<Snapshot>,
    next: Instant,
}
pub fn enter(handle: isize, size: [u32; 2]) -> Option<Restore> {
    let window = u32::try_from(handle).ok().filter(|w| *w != 0)?;
    access(|x| {
        let current = x.snapshot()?;
        let (w, h) = Layout::checked(current.relative()).ok()?.size();
        if size != [u32::from(w), u32::from(h)] {
            return None;
        }
        let previous = x.previous(window, &current);
        x.send(window, current.edges())?;
        Some(Restore {
            previous,
            current,
            pending: None,
            next: Instant::now(),
        })
    })
}
impl Restore {
    pub fn refresh(&mut self, handle: isize) {
        let now = Instant::now();
        if now < self.next || handle <= 0 {
            return;
        }
        self.next = now + Duration::from_millis(750);
        let Some(current) = access(Display::snapshot) else {
            self.pending = None;
            return;
        };
        if current == self.current || Layout::checked(current.relative()).is_err() {
            self.pending = None;
            return;
        }
        if self.pending.as_ref() != Some(&current) {
            self.pending = Some(current);
            return;
        }
        if access(|x| x.send(handle as u32, current.edges())).is_some() {
            self.current = current;
            self.pending = None;
        }
    }
    pub fn leave(self, handle: isize) {
        if handle <= 0 {
            return;
        }
        access(|x| {
            let snapshot = x.snapshot()?;
            let previous = if self
                .previous
                .iter()
                .all(|&i| (i as usize) < snapshot.screens.len())
            {
                self.previous
            } else {
                [snapshot.primary as u32; 4]
            };
            x.send(handle as u32, previous)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The parent is owned by this test. Never select a mask on the real
    // root window or send a fullscreen request to the user's window manager.
    #[test]
    fn isolated_x_server_delivers_client_message_to_the_requested_parent() {
        use x11rb::protocol::{
            Event,
            xproto::{CreateWindowAux, WindowClass},
        };
        if std::env::var_os("ZRC_TEST_X11").is_none() {
            return;
        }
        let (conn, index) = x11rb::connect(None).unwrap();
        let root = conn.setup().roots[index].root;
        let parent = conn.generate_id().unwrap();
        let target = conn.generate_id().unwrap();
        for (window, owner) in [(parent, root), (target, parent)] {
            conn.create_window(
                0,
                window,
                owner,
                0,
                0,
                64,
                64,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new(),
            )
            .unwrap()
            .check()
            .unwrap();
        }
        let atom = conn
            .intern_atom(false, b"_NET_WM_FULLSCREEN_MONITORS")
            .unwrap()
            .reply()
            .unwrap()
            .atom;
        let mut x = Display { conn, root, atom };
        assert!(!x.snapshot().unwrap().screens.is_empty());
        x.root = parent;
        x.conn
            .change_window_attributes(
                parent,
                &x11rb::protocol::xproto::ChangeWindowAttributesAux::new()
                    .event_mask(EventMask::SUBSTRUCTURE_NOTIFY),
            )
            .unwrap()
            .check()
            .unwrap();
        x.send(target, [1, 2, 0, 2]).unwrap();
        let Some(Event::ClientMessage(message)) = x.conn.poll_for_event().unwrap() else {
            panic!("Missing client message")
        };
        assert_eq!(message.window, target);
        assert_eq!(message.type_, atom);
        assert_eq!(message.format, 32);
        assert_eq!(message.data.as_data32(), [1, 2, 0, 2, 1]);
        x.conn.destroy_window(parent).unwrap().check().unwrap();
    }

    #[test]
    fn window_manager_indices_and_rdp_positions_use_different_origins() {
        let snap = Snapshot {
            screens: vec![
                Screen {
                    x: 0,
                    y: 900,
                    width: 1280,
                    height: 800,
                },
                Screen {
                    x: 1280,
                    y: 0,
                    width: 1600,
                    height: 900,
                },
                Screen {
                    x: 1280,
                    y: 900,
                    width: 1920,
                    height: 1080,
                },
            ],
            primary: 2,
        };
        assert_eq!(snap.edges(), [1, 2, 0, 2]);
        assert_eq!(snap.monitor_at(100, 1000), 0);
        assert_eq!(snap.monitor_at(100, 10), 2);
        let layout = Layout::checked(snap.relative()).unwrap();
        assert_eq!(layout.size(), (3200, 1980));
        assert_eq!((layout.screens[0].x, layout.screens[0].y), (0, 0));
        assert_eq!(layout.bounds.x, -1280);
        assert_eq!(layout.bounds.y, -900);
    }
}
