//! Set 1 physical scancodes. 0x100 denotes the E0 prefix on both adapters.
use iced::keyboard::key::Code;
macro_rules! physical_keys {
    ($($key:ident => $value:literal,)+) => {
        pub fn scan(key:Code)->Option<u16>{
            match key {
                $(Code::$key=>Some($value),)+
                Code::IntlYen=>Some(43),
                _=>None
            }
        }
        pub fn name(scan:u16)->&'static str {
            match scan {
                29=>return crate::tr("Ctrl izq."), 0x11d=>return crate::tr("Ctrl der."),
                42=>return crate::tr("Mayús izq."),54=>return crate::tr("Mayús der."),
                56=>return crate::tr("Alt izq."),0x138=>return crate::tr("Alt der."),
                58=>return crate::tr("Bloq Mayús"), 57=>return crate::tr("Espacio"),
                28=>return crate::tr("Intro"),0x153=>return crate::tr("Supr"),
                0x148=>return "↑",0x150=>return "↓",0x14b=>return "←",0x14d=>return "→",
                _=>{}
            }
            let raw=match scan {
                $($value=>stringify!($key),)+
                _=> "?"
            };
            raw.strip_prefix("Key").or_else(||raw.strip_prefix("Digit")).unwrap_or(raw)
        }
    };
}
physical_keys! {
        Escape => 1,
        Digit1 => 2,
        Digit2 => 3,
        Digit3 => 4,
        Digit4 => 5,
        Digit5 => 6,
        Digit6 => 7,
        Digit7 => 8,
        Digit8 => 9,
        Digit9 => 10,
        Digit0 => 11,
        Minus => 12,
        Equal => 13,
        Backspace => 14,
        Tab => 15,
        KeyQ => 16,
        KeyW => 17,
        KeyE => 18,
        KeyR => 19,
        KeyT => 20,
        KeyY => 21,
        KeyU => 22,
        KeyI => 23,
        KeyO => 24,
        KeyP => 25,
        BracketLeft => 26,
        BracketRight => 27,
        Enter => 28,
        ControlLeft => 29,
        KeyA => 30,
        KeyS => 31,
        KeyD => 32,
        KeyF => 33,
        KeyG => 34,
        KeyH => 35,
        KeyJ => 36,
        KeyK => 37,
        KeyL => 38,
        Semicolon => 39,
        Quote => 40,
        Backquote => 41,
        ShiftLeft => 42,
        Backslash => 43,
        KeyZ => 44,
        KeyX => 45,
        KeyC => 46,
        KeyV => 47,
        KeyB => 48,
        KeyN => 49,
        KeyM => 50,
        Comma => 51,
        Period => 52,
        Slash => 53,
        ShiftRight => 54,
        NumpadMultiply => 55,
        AltLeft => 56,
        Space => 57,
        CapsLock => 58,
        F1 => 59,
        F2 => 60,
        F3 => 61,
        F4 => 62,
        F5 => 63,
        F6 => 64,
        F7 => 65,
        F8 => 66,
        F9 => 67,
        F10 => 68,
        NumLock => 69,
        ScrollLock => 70,
        Numpad7 => 71,
        Numpad8 => 72,
        Numpad9 => 73,
        NumpadSubtract => 74,
        Numpad4 => 75,
        Numpad5 => 76,
        Numpad6 => 77,
        NumpadAdd => 78,
        Numpad1 => 79,
        Numpad2 => 80,
        Numpad3 => 81,
        Numpad0 => 82,
        NumpadDecimal => 83,
        IntlBackslash => 86,
        F11 => 87,
        F12 => 88,
        NumpadEnter => 0x11c,
        ControlRight => 0x11d,
        NumpadDivide => 0x135,
        PrintScreen => 0x137,
        AltRight => 0x138,
        Home => 0x147,
        ArrowUp => 0x148,
        PageUp => 0x149,
        ArrowLeft => 0x14b,
        ArrowRight => 0x14d,
        End => 0x14f,
        ArrowDown => 0x150,
        PageDown => 0x151,
        Insert => 0x152,
        Delete => 0x153,
        SuperLeft => 0x15b,
        SuperRight => 0x15c,
        ContextMenu => 0x15d,
}
pub fn layout() -> u32 {
    #[cfg(windows)]
    {
        let mut name = [0u16; 9];
        // This function runs on the UI thread before a connection starts.
        if unsafe {
            windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayoutNameW(
                name.as_mut_ptr(),
            )
        } != 0
            && let Ok(layout) = u32::from_str_radix(&String::from_utf16_lossy(&name[..8]), 16)
        {
            return layout;
        }
    }
    0
}
