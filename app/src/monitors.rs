//! Discover screens on this machine at connection time. Never import geometry.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Screen {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}
pub const ERROR: &str =
    "Se requieren de 2 a 16 pantallas con un área total de hasta 8192 × 8192 y 32 megapíxeles.";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Layout {
    pub screens: Vec<Screen>,
    pub bounds: Screen,
}
impl Layout {
    pub fn local() -> Result<Self, &'static str> {
        Self::new(local())
    }
    fn new(screens: Vec<Screen>) -> Result<Self, &'static str> {
        if screens.len() < 2 {
            return Err(ERROR);
        }
        Self::checked(screens)
    }
    pub fn current() -> Result<Self, &'static str> {
        Self::checked(local())
    }
    pub fn checked(mut screens: Vec<Screen>) -> Result<Self, &'static str> {
        if !(1..=16).contains(&screens.len())
            || screens.iter().filter(|r| r.x == 0 && r.y == 0).count() != 1
            || screens.iter().any(|r| {
                !(200..=8192).contains(&r.width)
                    || !(200..=8192).contains(&r.height)
                    || !(-8192..=8192).contains(&r.x)
                    || !(-8192..=8192).contains(&r.y)
            })
        {
            return Err(ERROR);
        }
        screens.sort_by_key(|r| (r.x != 0 || r.y != 0, r.x, r.y));
        let x = screens.iter().map(|r| r.x).min().ok_or(ERROR)?;
        let y = screens.iter().map(|r| r.y).min().ok_or(ERROR)?;
        let width = screens.iter().map(|r| r.x + r.width).max().ok_or(ERROR)? - x;
        let height = screens.iter().map(|r| r.y + r.height).max().ok_or(ERROR)? - y;
        if width > 8192 || height > 8192 || width * height > 33554432 {
            return Err(ERROR);
        }
        for (i, a) in screens.iter().enumerate() {
            if screens[..i].iter().any(|b| {
                a.x < b.x + b.width
                    && a.x + a.width > b.x
                    && a.y < b.y + b.height
                    && a.y + a.height > b.y
            }) {
                return Err(ERROR);
            }
        }
        Ok(Self {
            screens,
            bounds: Screen {
                x,
                y,
                width,
                height,
            },
        })
    }
    pub fn size(&self) -> (u16, u16) {
        (self.bounds.width as u16, self.bounds.height as u16)
    }
}

/// Hotplug often exposes several transient topologies. Accept a change only
/// after two identical polls, including when only the primary screen remains.
pub struct Watch {
    applied: Layout,
    next: Option<Layout>,
}
impl Watch {
    pub fn new(layout: Layout) -> Self {
        Self {
            applied: layout,
            next: None,
        }
    }
    pub fn observe(&mut self, value: Option<Layout>) -> Option<&Layout> {
        match value {
            Some(layout) if layout != self.applied => {
                if self.next.as_ref() == Some(&layout) {
                    self.next = None;
                    self.applied = layout;
                    return Some(&self.applied);
                }
                self.next = Some(layout);
            }
            _ => self.next = None,
        }
        None
    }
}

#[cfg(windows)]
fn local() -> Vec<Screen> {
    use windows_sys::Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR},
    };
    unsafe extern "system" fn visit(_: HMONITOR, _: HDC, rect: *mut RECT, data: LPARAM) -> i32 {
        if rect.is_null() {
            return 0;
        }
        // SAFETY: EnumDisplayMonitors invokes this synchronously for each display.
        let r = unsafe { *rect };
        let screens = unsafe { &mut *(data as *mut Vec<Screen>) };
        screens.push(Screen {
            x: r.left,
            y: r.top,
            width: r.right - r.left,
            height: r.bottom - r.top,
        });
        1
    }
    let mut screens = Vec::new();
    // SAFETY: the vector outlives all callbacks and no device context is retained.
    if unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(visit),
            std::ptr::from_mut(&mut screens) as LPARAM,
        )
    } == 0
    {
        screens.clear();
    }
    screens
}
#[cfg(target_os = "linux")]
mod sway;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
mod linux {
    use super::{sway, x11};
    pub enum Restore {
        X11(x11::Restore),
        Global(sway::Restore),
    }
    pub fn enter(handle: isize, size: [u32; 2]) -> Option<Restore> {
        if sway::available() && handle == 0 {
            sway::enter(size).map(Restore::Global)
        } else {
            x11::enter(handle, size).map(Restore::X11)
        }
    }
    impl Restore {
        pub fn global(&self) -> bool {
            matches!(self, Self::Global(_))
        }
        pub fn refresh(&mut self, handle: isize) {
            // A global Sway window automatically follows output changes.
            if let Self::X11(x) = self {
                x.refresh(handle)
            }
        }
        pub fn leave(self, handle: isize) {
            match self {
                Self::X11(x) => x.leave(handle),
                Self::Global(s) => s.leave(),
            }
        }
    }
}
#[cfg(target_os = "linux")]
pub use linux::{Restore, enter};
#[cfg(target_os = "linux")]
fn local() -> Vec<Screen> {
    if sway::available() {
        sway::screens().unwrap_or_default()
    } else {
        x11::screens().unwrap_or_default()
    }
}
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac::local;
#[cfg(target_os = "macos")]
pub use mac::{Restore, enter, snapshot};

// AppKit uses the bottom-left corner of the primary display. RDP uses
// its top-left corner. Flipping a rectangle twice returns the original.
#[cfg(any(test, target_os = "macos"))]
fn flip(rect: Screen, primary_height: i32) -> Option<Screen> {
    let y = primary_height
        .checked_sub(rect.y)?
        .checked_sub(rect.height)?;
    Some(Screen { y, ..rect })
}

pub fn supported() -> bool {
    #[cfg(target_os = "macos")]
    return mac::supported();
    #[cfg(target_os = "linux")]
    return sway::available() || x11::available();
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    cfg!(windows)
}
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn local() -> Vec<Screen> {
    Vec::new()
}

#[cfg(windows)]
mod span {
    use super::Layout;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    pub struct Restore {
        placement: WINDOWPLACEMENT,
        watch: super::Watch,
        next: std::time::Instant,
    }
    pub fn enter(handle: isize, size: [u32; 2]) -> Option<Restore> {
        let layout = Layout::current().ok()?;
        let bounds = layout.bounds;
        if size != [bounds.width as u32, bounds.height as u32] || handle == 0 {
            return None;
        }
        let hwnd = handle as *mut _;
        let mut saved = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: handle belongs to this app window, on its own event thread.
        unsafe {
            if GetWindowPlacement(hwnd, &mut saved) == 0 {
                return None;
            }
            if IsZoomed(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            if SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                bounds.x,
                bounds.y,
                bounds.width,
                bounds.height,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
            ) == 0
            {
                SetWindowPlacement(hwnd, &saved);
                return None;
            }
        }
        Some(Restore {
            placement: saved,
            watch: super::Watch::new(layout),
            next: std::time::Instant::now(),
        })
    }
    impl Restore {
        pub fn refresh(&mut self, handle: isize) {
            let now = std::time::Instant::now();
            if handle == 0 || now < self.next {
                return;
            }
            self.next = now + std::time::Duration::from_millis(750);
            let hwnd = handle as *mut _;
            // SAFETY: OS window handle originally obtained from this live app.
            if unsafe { IsIconic(hwnd) != 0 } {
                return;
            }
            self.follow(handle, Layout::current().ok());
        }
        pub(super) fn follow(&mut self, handle: isize, current: Option<Layout>) {
            if let Some(layout) = self.watch.observe(current) {
                let hwnd = handle as *mut _;
                let b = layout.bounds;
                // SAFETY: move only this client's span, preserving activation and z-order.
                unsafe {
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        b.x,
                        b.y,
                        b.width,
                        b.height,
                        SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
                    );
                }
            }
        }
        pub fn leave(self, handle: isize) {
            // SAFETY: restore the placement captured for this same live window.
            unsafe {
                SetWindowPlacement(handle as *mut _, &self.placement);
            }
        }
    }
}
#[cfg(windows)]
pub use span::{Restore, enter};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn appkit_coordinates_keep_primary_origin_and_round_trip_stacked_screens() {
        let main = Screen {
            x: 0,
            y: 0,
            width: 1440,
            height: 900,
        };
        let above = Screen {
            x: -240,
            y: 900,
            width: 1920,
            height: 1080,
        };
        let below = Screen {
            x: 0,
            y: -800,
            width: 1280,
            height: 800,
        };
        let a = flip(above, main.height).unwrap();
        let b = flip(below, main.height).unwrap();
        assert_eq!((a.y, b.y), (-1080, 900));
        assert_eq!(flip(main, main.height), Some(main));
        assert_eq!(flip(a, main.height), Some(above));
        let layout = Layout::new(vec![a, b, main]).unwrap();
        assert_eq!(layout.screens[0], main);
        assert_eq!(
            flip(layout.bounds, main.height).unwrap(),
            Screen {
                x: -240,
                y: -800,
                width: 1920,
                height: 2780
            }
        );
        assert!(
            flip(
                Screen {
                    y: i32::MIN,
                    ..main
                },
                main.height
            )
            .is_none()
        );
    }
    #[test]
    fn topology_debounces_transient_changes_and_allows_a_single_remaining_screen() {
        let main = Screen {
            x: 0,
            y: 0,
            width: 1440,
            height: 900,
        };
        let two = Layout::new(vec![main, Screen { x: 1440, ..main }]).unwrap();
        let one = Layout::checked(vec![main]).unwrap();
        let mut watch = Watch::new(two.clone());
        assert!(watch.observe(Some(one.clone())).is_none());
        assert!(watch.observe(None).is_none());
        assert!(watch.observe(Some(one.clone())).is_none());
        assert!(watch.observe(Some(two.clone())).is_none());
        assert!(watch.observe(Some(one.clone())).is_none());
        assert_eq!(watch.observe(Some(one.clone())), Some(&one));
        assert!(watch.observe(Some(one)).is_none());
        assert!(watch.observe(Some(two.clone())).is_none());
        assert_eq!(watch.observe(Some(two.clone())), Some(&two));
        assert!(Layout::checked(Vec::new()).is_err());
    }

    #[test]
    fn layout_combines_left_and_upper_displays_and_rejects_mirrors() {
        let primary = Screen {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let left = Screen {
            x: -1280,
            y: 210,
            width: 1280,
            height: 720,
        };
        let top = Screen {
            x: 0,
            y: -1080,
            ..primary
        };
        let layout = Layout::new(vec![left, primary, top]).unwrap();
        assert_eq!(layout.screens[0], primary);
        assert_eq!(layout.size(), (3200, 2160));
        assert_eq!(layout.bounds.x, -1280);
        assert_eq!(layout.bounds.y, -1080);
        assert!(Layout::new(vec![primary, primary]).is_err());
        assert!(Layout::new(vec![primary]).is_err());
        assert!(Layout::new(vec![primary, Screen { x: 8000, ..primary }]).is_err());
    }
}

#[cfg(all(test, windows))]
#[test]
fn hidden_window_spans_local_layout_and_restores_original_bounds() {
    use windows_sys::Win32::{Foundation::RECT, UI::WindowsAndMessaging::*};
    let Ok(layout) = Layout::local() else { return };
    let bounds = layout.bounds;
    let class = "STATIC".encode_utf16().chain([0]).collect::<Vec<_>>();
    // SAFETY: this is an owned, invisible popup of the built-in STATIC class.
    // No application window or focus changes. Destroy it on this same thread.
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            100,
            110,
            640,
            480,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        assert!(!hwnd.is_null());
        let read = || {
            let mut r = RECT::default();
            assert_ne!(GetWindowRect(hwnd, &mut r), 0);
            Screen {
                x: r.left,
                y: r.top,
                width: r.right - r.left,
                height: r.bottom - r.top,
            }
        };
        let before = read();
        assert!(enter(hwnd as isize, [1, 1]).is_none());
        let mut restore =
            enter(hwnd as isize, [bounds.width as u32, bounds.height as u32]).unwrap();
        let during = read();
        let one = Layout::checked(vec![layout.screens[0]]).unwrap();
        restore.follow(hwnd as isize, Some(one.clone()));
        let unsettled = read();
        restore.follow(hwnd as isize, Some(one.clone()));
        let primary = read();
        restore.follow(hwnd as isize, Some(layout.clone()));
        restore.follow(hwnd as isize, Some(layout));
        let restored = read();
        restore.leave(hwnd as isize);
        let after = read();
        DestroyWindow(hwnd);
        assert_eq!(during, bounds);
        assert_eq!(unsettled, bounds);
        assert_eq!(primary, one.bounds);
        assert_eq!(restored, bounds);
        assert_eq!(after, before);
    }
}
