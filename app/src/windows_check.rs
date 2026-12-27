//! Interactive test of the actual Win32 window, shell accelerator route and
//! two loopback RDP servers. The normal shipping binary excludes this module.
use super::*;
use std::{
    ptr::null_mut,
    sync::{OnceLock, atomic::AtomicUsize},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
const MARK: usize = 0x5a524343;
static PROBE: AtomicUsize = AtomicUsize::new(0);
static PASS_THROUGH: AtomicUsize = AtomicUsize::new(0);
static MONITORS: OnceLock<Vec<RECT>> = OnceLock::new();
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::args().any(|a| a == "--verificar-win"))
}
// Last-resort stop for only the tagged Win taps if the real hook fails.
// Do not allow the test itself to open the Start menu.
unsafe extern "system" fn guard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && (*(lp as *const KBDLLHOOKSTRUCT)).dwExtraInfo == MARK {
            if (*(lp as *const KBDLLHOOKSTRUCT)).vkCode == u32::from(VK_F24) {
                PROBE.fetch_add(1, Ordering::Relaxed);
                return 1;
            }
            PASS_THROUGH.fetch_add(1, Ordering::Relaxed);
            return 1;
        }
        CallNextHookEx(null_mut(), code, wp, lp)
    }
}
unsafe extern "system" fn monitor(_: HMONITOR, _: HDC, rect: *mut RECT, out: LPARAM) -> i32 {
    unsafe {
        (*(out as *mut Vec<RECT>)).push(*rect);
    }
    1
}
fn screens() -> &'static [RECT] {
    MONITORS.get_or_init(|| {
        let mut list = Vec::<RECT>::new();
        unsafe {
            EnumDisplayMonitors(
                null_mut(),
                std::ptr::null(),
                Some(monitor),
                (&mut list as *mut Vec<RECT>) as isize,
            );
        }
        list.retain(|m| m.right - m.left >= 800 && m.bottom - m.top >= 600);
        list
    })
}
fn win_taps(a: &App, hwnd: HWND) {
    assert!(a.focused && a.shell_capture);
    let raw = hwnd as usize;
    std::thread::spawn(move || unsafe {
        // Check that the test guard works before sending either Win key.
        PROBE.store(0, Ordering::Relaxed);
        for (vk, scan) in [(VK_F24, 0x76), (VK_LWIN, 0x5b), (VK_RWIN, 0x5c)] {
            if GetForegroundWindow() != raw as HWND
                || (vk != VK_F24 && PROBE.load(Ordering::Relaxed) != 2)
            {
                return;
            }
            let mut pair = [INPUT::default(); 2];
            for (i, k) in pair.iter_mut().enumerate() {
                k.r#type = INPUT_KEYBOARD;
                k.Anonymous.ki = KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: (if vk == VK_F24 {
                        0
                    } else {
                        KEYEVENTF_EXTENDEDKEY
                    }) | if i == 1 { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: MARK,
                };
            }
            if SendInput(2, pair.as_ptr(), size_of::<INPUT>() as i32) != 2 {
                return;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    });
}
fn assert_win(a: &App, index: usize) {
    assert!(a.focused && a.shell_capture);
    assert_eq!(
        PASS_THROUGH.load(Ordering::Relaxed),
        0,
        "Win reached the fallback guard"
    );
    for (j, (_, _, receiver)) in a.test.as_ref().unwrap().pair.iter().enumerate() {
        let seq = receiver.3.swap(0, Ordering::Relaxed);
        assert_eq!(
            seq,
            if j == index { 0x1234 } else { 0 },
            "Unexpected Win sequence on tab {j}"
        );
    }
    eprintln!(
        "Win left/right down and up via {}, focus retained",
        a.tabs[index].profile.engine
    );
}
// Post only to this isolated test's windows. Do not move the user's pointer
// or synthesize global input. Let Iced lay out the pressed tab before release.
fn mouse_message(app: &App, message: u32, x: f32, y: f32) {
    let coord = |n: f32| (n * app.scale).round() as i16 as u16 as isize;
    let pos = coord(x) | (coord(y) << 16);
    let hwnd = app.placement.native_id as HWND;
    assert!(!hwnd.is_null());
    assert_ne!(
        unsafe { PostMessageW(hwnd, message, usize::from(message == WM_LBUTTONDOWN), pos) },
        0
    );
}

// Only address the isolated test window. Keep the host pointer untouched.
pub(super) fn drag_split(app: &App, press: bool) {
    let area = app.mosaic_regions()[&app.active];
    let x = app.sidebar_width() + crate::workspace::TILE_GAP * 1.5 + area.width;
    let y = crate::workspace::BAR * 2. + crate::workspace::TILE_GAP + area.height * 0.4;
    if press {
        mouse_message(app, WM_MOUSEMOVE, x, y);
        mouse_message(app, WM_LBUTTONDOWN, x, y);
    } else {
        mouse_message(app, WM_MOUSEMOVE, x - 112., y);
        mouse_message(app, WM_LBUTTONUP, x - 112., y);
    }
}

pub(super) fn press_tile(app: &App, source: u64) {
    let r = app.mosaic_regions()[&source];
    let x = app.sidebar_width() + crate::workspace::TILE_GAP + r.x + 42.;
    let y = crate::workspace::BAR * 2. + crate::workspace::TILE_GAP + r.y + 16.;
    mouse_message(app, WM_MOUSEMOVE, x, y);
    mouse_message(app, WM_LBUTTONDOWN, x, y);
}

pub(super) fn drop_tile(app: &App) {
    let p = app.placement.cursor;
    mouse_message(app, WM_MOUSEMOVE, p.x, p.y);
    mouse_message(app, WM_LBUTTONUP, p.x, p.y);
}

pub(super) fn press_tab(root: &App, returning: bool) -> Job {
    let (app, x) = if returning {
        (root.windows.first_key_value().unwrap().1, 55.)
    } else {
        // Third tab after sidebar, Home, Mosaic and two full width tabs.
        (root, root.sidebar_width() + 30. + 99. + 2. * 149. + 36.)
    };
    mouse_message(app, WM_MOUSEMOVE, x, 20.);
    mouse_message(app, WM_LBUTTONDOWN, x, 20.);
    Task::perform(tokio::time::sleep(Duration::from_millis(180)), move |_| {
        Message::Test(Step::DropTab(returning))
    })
}

pub(super) fn drop_tab(root: &App, returning: bool) {
    let (app, x, y) = if returning {
        let child = root.windows.first_key_value().unwrap().1;
        let at = root.placement.origin.unwrap();
        let from = child.placement.origin.unwrap();
        let factor = root.scale / child.scale;
        let left = (at.x + 48.) * factor - from.x;
        let x = if left < 0. {
            left
        } else {
            (at.x + root.size.width - 48.) * factor - from.x
        };
        (child, x, (at.y + 20.) * factor - from.y)
    } else {
        (root, root.size.width + 50., 140.)
    };
    assert!(
        app.placement.drag.is_some(),
        "The native press did not reach a tab"
    );
    mouse_message(app, WM_MOUSEMOVE, x, y);
    mouse_message(app, WM_LBUTTONUP, x, y);
}

pub(super) fn f11(hwnd: HWND) {
    unsafe {
        for (msg, flags) in [(WM_KEYDOWN, 0x00570001_u32), (WM_KEYUP, 0xc0570001)] {
            assert_ne!(PostMessageW(hwnd, msg, VK_F11 as usize, flags as isize), 0);
        }
    }
}
pub fn later(i: usize) -> Job {
    Task::perform(
        tokio::time::sleep(Duration::from_millis(if i <= 1 { 900 } else { 420 })),
        move |_| Message::Test(Step::Win(i)),
    )
}
fn check(hwnd: HWND, monitor: RECT, full: bool) -> bool {
    unsafe {
        let mut r = RECT::default();
        let mut c = RECT::default();
        assert_ne!(GetWindowRect(hwnd, &mut r), 0);
        assert_ne!(GetClientRect(hwnd, &mut c), 0);
        let edges = [r.left, r.top, r.right, r.bottom];
        let want = [monitor.left, monitor.top, monitor.right, monitor.bottom];
        let w = monitor.right - monitor.left;
        let h = monitor.bottom - monitor.top;
        let foreground = GetForegroundWindow() == hwnd;
        let owns_edge = [
            (1, h / 2),
            (w / 2, 1),
            (w - 2, h / 2),
            (w / 2, h - 2),
            (w / 4, h - 2),
            (3 * w / 4, h - 2),
        ]
        .into_iter()
        .all(|(dx, dy)| {
            GetAncestor(
                WindowFromPoint(POINT {
                    x: monitor.left + dx,
                    y: monitor.top + dy,
                }),
                GA_ROOT,
            ) == hwnd
        });
        let top = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
        eprintln!(
            "full={full} foreground={foreground} monitor={want:?} window={edges:?} client={}x{} edges={owns_edge} topmost={top}",
            c.right, c.bottom
        );
        if full {
            foreground && top && edges == want && c.right == w && c.bottom == h && owns_edge
        } else {
            !top && edges != want
        }
    }
}
pub fn step(a: &mut App, i: usize) -> Job {
    let Some(id) = a.window else { return later(0) };
    let hwnd = shortcuts::test_hwnd();
    assert!(!hwnd.is_null(), "no HWND on Iced's thread");
    if i == 0 {
        assert!(!screens().is_empty());
        unsafe {
            assert!(
                !SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(guard),
                    GetModuleHandleW(std::ptr::null()),
                    0
                )
                .is_null()
            );
        }
        for j in 0..2 {
            let mut profile = a.saved[j].clone();
            let (addr, pin, _) = &a.test.as_ref().unwrap().pair[j];
            profile.server = addr.clone();
            a.spawn(profile, Zeroizing::default(), Some(*pin));
        }
        a.select(1);
        return Task::batch([window::gain_focus(id), later(1)]);
    }
    assert!(a.tabs.iter().all(Tab::live));
    assert_eq!(
        unsafe { GetForegroundWindow() },
        hwnd,
        "The test window lost focus"
    );
    let n = (i - 1) / 9;
    let part = (i - 1) % 9;
    let Some(&m) = screens().get(n) else {
        let sizes: Vec<_> = screens()
            .iter()
            .map(|r| [r.right - r.left, r.bottom - r.top])
            .collect();
        let report = serde_json::json!({
            "monitors":sizes,"fullscreen_checks":2*n,
            "windowed_restore_checks":2*n,
            "win_taps_per_engine":2*n,"engines":["FreeRDP","IronRDP"],
            "win_events_passed_to_guard":PASS_THROUGH.load(Ordering::Relaxed),
            "ok":true
        });
        let dir = &a.test.as_ref().unwrap().dir;
        fs::write(
            dir.join("native.json"),
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
        return iced::exit();
    };
    let task = match part {
        0 => {
            assert!(!a.full && unsafe { IsZoomed(hwnd) == 0 });
            a.select(1);
            unsafe {
                assert_ne!(
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        m.left + 24,
                        m.top + 24,
                        880,
                        650,
                        SWP_NOZORDER | SWP_NOACTIVATE
                    ),
                    0
                );
            }
            Job::none()
        }
        1 | 5 => {
            let zoom = part == 5;
            assert_eq!(a.maximized, zoom);
            assert_eq!(unsafe { IsZoomed(hwnd) != 0 }, zoom);
            f11(hwnd);
            Job::none()
        }
        2 | 6 => {
            assert!(a.full && check(hwnd, m, true));
            let w = (m.right - m.left).min(8192) as u16 & !3;
            let h = (m.bottom - m.top).min(4096) as u16 & !1;
            assert_eq!(a.target(), (w, h));
            let _ = a.update(Message::LocalKeyboard);
            win_taps(a, hwnd);
            Job::none()
        }
        3 | 7 => {
            assert_win(a, usize::from(part == 7));
            let _ = a.update(Message::LocalKeyboard);
            f11(hwnd);
            Job::none()
        }
        4 => {
            assert!(!a.full && check(hwnd, m, false));
            assert_eq!(unsafe { IsZoomed(hwnd) }, 0);
            a.select(2);
            assert!(!a.shell_capture);
            let _ = a.update(Message::LocalKeyboard);
            assert!(a.shell_capture);
            let _ = a.update(Message::LocalKeyboard);
            assert!(!a.shell_capture);
            a.update(Message::Maximize)
        }
        8 => {
            assert!(!a.full && check(hwnd, m, false));
            assert!(a.maximized && unsafe { IsZoomed(hwnd) != 0 });
            a.update(Message::Maximize)
        }
        _ => unreachable!(),
    };
    Task::batch([task, later(i + 1)])
}

pub(super) fn memory_step(n: u8) -> Job {
    Task::perform(
        tokio::time::sleep(Duration::from_millis(if n == 6 { 4200 } else { 1600 })),
        move |_| Message::Test(Step::Memory(n)),
    )
}

// Measure the client process only, with a separate loopback server process.
pub(super) fn memory(a: &mut App, n: u8) -> Job {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2},
        Threading::GetCurrentProcess,
    };
    let mut info = PROCESS_MEMORY_COUNTERS_EX2::default();
    let len = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    info.cb = len;
    assert_ne!(
        unsafe {
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                std::ptr::from_mut(&mut info).cast(),
                len,
            )
        },
        0
    );
    let textures = screen::TEXTURE_BYTES.load(Ordering::Relaxed);
    let test = a.test.as_ref().unwrap();
    let sample = serde_json::json!({
        "step": n,
        "profiles": a.saved.len(),
        "sessions": a.tabs.len(),
        "private_resident": info.PrivateWorkingSetSize,
        "resident": info.WorkingSetSize,
        "private": info.PrivateUsage,
        "textures": textures,
        "backend": std::env::var("WGPU_BACKEND").ok(),
        "paused": a.tabs.iter().filter(|t| t.link.frame.lock().unwrap().suspended).count(),
        "hidden_polls": test.hidden_polls,
    });
    let dir = &test.dir;
    fs::write(dir.join(format!("memory-{n}.json")), sample.to_string()).unwrap();
    if (1..=7).contains(&n) {
        assert!(a.tabs.iter().all(|t| t.live() && t.size == [1920, 1080]));
    }
    match n {
        0..=3 => {
            let (addr, pin, _) = &a.test.as_ref().unwrap().pair[n as usize];
            let mut p = a.saved[n as usize].clone();
            p.server = addr.clone();
            p.username = "lab".into();
            p.nla = false;
            p.engine = if n.is_multiple_of(2) {
                Engine::FreeRDP
            } else {
                Engine::IronRDP
            };
            let size = a.size;
            a.size = Size::new(
                1920. / a.scale + workspace::RAIL,
                1080. / a.scale + workspace::CHROME,
            );
            a.desk.layout = Layout::Single;
            a.spawn(p, Zeroizing::default(), Some(*pin));
            a.size = size;
        }
        4 => {
            let _ = a.work(Action::LayoutMode(Layout::Grid));
        }
        5 => {
            assert_eq!(textures, 4 * 1920 * 1080 * 4);
            a.test.as_mut().unwrap().hidden_polls = 0;
            a.select(HOME);
        }
        6 => {
            // Allow in-flight damage, resize and the one-shot trim deadline.
            assert!(
                test.hidden_polls <= 5,
                "Hidden sessions kept polling the UI"
            );
            assert_eq!(textures, 0, "Hidden textures");
            assert_eq!(sample["paused"], 2);
            a.test.as_mut().unwrap().before = a
                .tabs
                .iter()
                .map(|t| t.link.frame.lock().unwrap().serial)
                .collect();

            let _ = a.work(Action::LayoutMode(Layout::Grid));
        }
        7 => {
            assert_eq!(textures, 4 * 1920 * 1080 * 4);
            for (t, serial) in a.tabs.iter().zip(&a.test.as_ref().unwrap().before) {
                let f = t.link.frame.lock().unwrap();
                assert!(!f.suspended && f.serial > *serial);
            }
            a.tabs.clear();
            a.select(HOME);
        }
        8 => {
            assert_eq!(textures, 0, "Last texture");
            for i in 4..500 {
                a.saved.push(Profile {
                    name: format!("Equipo {i}"),
                    server: format!("host-{i}.invalid"),
                    ..Profile::default()
                });
            }
        }
        _ => return iced::exit(),
    }
    memory_step(n + 1)
}
