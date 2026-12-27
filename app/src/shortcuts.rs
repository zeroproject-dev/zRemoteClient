//! Foreground-only Windows shell accelerators. Ordinary keyboard input stays in
//! winit (including its AltGr handling). No text, logging or RDP work in the hook.
use std::{
    cell::Cell,
    ptr::null_mut,
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

thread_local! {
    static WINDOW: Cell<HWND> = const {Cell::new(null_mut())};
    static FAILED: Cell<bool> = const {Cell::new(false)};
    static LOCAL_KEYS: Cell<u16> = const {Cell::new(0)};
    static GRABBED: Cell<u16> = const {Cell::new(0)};
}
// A disabled worker stops forwarding immediately, even if its WM_QUIT is pending.
static OWNER: AtomicU32 = AtomicU32::new(0);
#[cfg(feature = "test-desktop")]
pub fn test_hwnd() -> HWND {
    WINDOW.get()
}
pub fn window(hwnd: HWND) {
    if WINDOW.get() == hwnd {
        return;
    }
    capture(false);
    if WINDOW.get().is_null() {
        // winit subscribes to raw keyboard DeviceEvents at startup. On Windows
        // build 26300 that prevents WH_KEYBOARD_LL delivery while we're focused.
        // Iced only uses normal key messages. Drop this process's redundant HID
        // keyboard subscription, leaving raw mouse and other processes alone.
        use windows_sys::Win32::UI::Input::{
            RAWINPUTDEVICE, RIDEV_REMOVE, RegisterRawInputDevices,
        };
        let unused = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 6,
            dwFlags: RIDEV_REMOVE,
            hwndTarget: null_mut(),
        };
        if unsafe { RegisterRawInputDevices(&unused, 1, size_of::<RAWINPUTDEVICE>() as u32) } == 0 {
            return;
        }
    }
    WINDOW.set(hwnd);
}
fn slot(vk: u16) -> Option<u16> {
    match vk {
        VK_LWIN => Some(1),
        VK_RWIN => Some(2),
        VK_TAB => Some(4),
        VK_ESCAPE => Some(8),
        VK_F4 => Some(16),
        VK_SPACE => Some(32),
        _ => None,
    }
}
fn take(vk: u16, alt: bool, ctrl: bool) -> bool {
    match vk {
        VK_LWIN | VK_RWIN => true,
        VK_TAB | VK_F4 | VK_SPACE => alt,
        VK_ESCAPE => alt || ctrl,
        _ => false,
    }
}
// Only shell shortcuts for our current foreground window. Windows keyboard
// remappers can emit an injected Win key. Sending WM_KEY* to our own HWND
// below does not feed the low-level hook again.
unsafe extern "system" fn callback(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let hwnd = WINDOW.get();
    unsafe {
        if code == HC_ACTION as i32
            && !hwnd.is_null()
            && GetForegroundWindow() == hwnd
            && OWNER.load(Ordering::Acquire) == GetCurrentThreadId()
        {
            let key = &*(lp as *const KBDLLHOOKSTRUCT);
            if let Some(bit) = slot(key.vkCode as u16) {
                let down = key.flags & LLKHF_UP == 0;
                // If a key was already held on focus gain, its release belongs to Windows.
                if LOCAL_KEYS.get() & bit != 0 {
                    if !down {
                        LOCAL_KEYS.set(LOCAL_KEYS.get() & !bit);
                    }
                    return CallNextHookEx(null_mut(), code, wp, lp);
                }
                let grabbed = GRABBED.get();
                let held = grabbed & bit != 0;
                let ctrl = GetAsyncKeyState(VK_CONTROL as i32) < 0;
                let alt = key.flags & LLKHF_ALTDOWN != 0;
                if held || (down && take(key.vkCode as u16, alt, ctrl)) {
                    // Preserve scan, E0 and repeat semantics for the normal winit pipeline.
                    let (scan, e0) = match key.vkCode as u16 {
                        VK_LWIN => (0x5b, 1),
                        VK_RWIN => (0x5c, 1),
                        _ => (key.scanCode & 255, key.flags & LLKHF_EXTENDED),
                    };
                    let bits = 1
                        | (scan << 16)
                        | (e0 << 24)
                        | (u32::from(held) << 30)
                        | (u32::from(!down) << 31);
                    if PostMessageW(
                        hwnd,
                        if down { WM_KEYDOWN } else { WM_KEYUP },
                        key.vkCode as usize,
                        bits as isize,
                    ) != 0
                    {
                        GRABBED.set(if down { grabbed | bit } else { grabbed & !bit });
                        return 1;
                    }
                }
            }
        }
        CallNextHookEx(null_mut(), code, wp, lp)
    }
}
pub fn capture(active: bool) -> bool {
    let hwnd = WINDOW.get();
    if !active || hwnd.is_null() {
        FAILED.set(false);
        let tid = OWNER.swap(0, Ordering::AcqRel);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_QUIT, 0, 0);
            }
        }
        return false;
    }
    if OWNER.load(Ordering::Acquire) != 0 {
        return true;
    }
    // A denied hook should not trigger a new worker on every frame.
    if FAILED.get() {
        return false;
    }
    let started = start(hwnd);
    FAILED.set(!started);
    started
}
fn start(hwnd: HWND) -> bool {
    let (tx, rx) = mpsc::sync_channel(0);
    let raw = hwnd as usize;
    if std::thread::Builder::new()
        .name("zrc-shell-keys".into())
        .spawn(move || {
            // Keep this pump independent of wgpu surface swaps and window resizes.
            // No socket access, text processing, or waits for the UI in the callback.
            unsafe {
                let tid = GetCurrentThreadId();
                let mut msg = MSG::default();
                PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
                WINDOW.set(raw as HWND);
                let mut held = 0;
                for vk in [VK_LWIN, VK_RWIN, VK_TAB, VK_ESCAPE, VK_F4, VK_SPACE] {
                    if GetAsyncKeyState(i32::from(vk)) < 0 {
                        held |= slot(vk).unwrap_or(0)
                    }
                }
                LOCAL_KEYS.set(held);
                let hook = SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(callback),
                    GetModuleHandleW(std::ptr::null()),
                    0,
                );
                if hook.is_null() {
                    return;
                }
                if tx.send(tid).is_ok() {
                    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                UnhookWindowsHookEx(hook);
                let _ = OWNER.compare_exchange(tid, 0, Ordering::AcqRel, Ordering::Acquire);
            }
        })
        .is_err()
    {
        return false;
    }
    if let Ok(tid) = rx.recv_timeout(Duration::from_millis(250)) {
        OWNER.store(tid, Ordering::Release);
        true
    } else {
        false
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_system_combinations() {
        assert!(take(VK_LWIN, false, false));
        assert!(take(VK_TAB, true, false));
        assert!(take(VK_F4, true, false));
        assert!(take(VK_ESCAPE, false, true));
        assert!(!take(VK_TAB, false, true));
        assert!(!take(VK_ESCAPE, false, false));
        assert_eq!(slot(VK_RMENU), None);
        assert_eq!(slot(VK_LCONTROL), None);
        assert_eq!(slot(VK_N), None);
    }
}
