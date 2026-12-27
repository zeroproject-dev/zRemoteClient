//! Test the desktop router itself without operating-system input or live sockets.
use super::*;
use iced::keyboard::{
    Event as K, Key, Location, Modifiers as M,
    key::{Code, Physical},
};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
fn key(app: &mut App, c: Code, down: bool, repeat: bool, m: M) {
    let key = Key::Unidentified;
    let modified_key = Key::Unidentified;
    let location = Location::Standard;
    let physical_key = Physical::Code(c);
    let modifiers = m;
    let _ = app.key(if down {
        K::KeyPressed {
            key,
            modified_key,
            location,
            physical_key,
            modifiers,
            repeat,
            text: None,
        }
    } else {
        K::KeyReleased {
            key,
            modified_key,
            location,
            physical_key,
            modifiers,
        }
    });
}
pub(super) fn add(app: &mut App, id: u64) -> mpsc::Receiver<Input> {
    let (link, rx) = session::mock(Arc::new(Mutex::new(screen::Frame::default())));
    app.tabs.push(Tab {
        capture: Default::default(),
        id,
        link,
        profile: Profile::default(),
        cert: None,
        error: None,
        size: [1280, 720],
        mode: Mode::Adaptive,
        cursor: pointer::Cursor::Default,
        fallback: false,
        requested: (1280, 720),
        resizing: None,
        keys: Default::default(),
        buttons: 0,
        pointer: (0, 0),
    });
    app.select(id);
    rx
}
#[test]
fn end_keeps_the_error_tab_but_releases_its_desktop() {
    let mut a = App::empty(Preferences::default());
    let _input = add(&mut a, 1);
    let (tx, rx) = std::sync::mpsc::channel();
    a.tabs[0].link.notices = rx;
    let frame = a.tabs[0].link.frame.clone();
    frame
        .lock()
        .unwrap()
        .packed([16, 16], [0, 0, 16, 16], vec![0; 256])
        .unwrap();
    assert!(tx.send(Notice::End("connection closed".into())).is_ok());
    a.poll();
    assert_eq!(a.tabs.len(), 1);
    assert_eq!(a.tabs[0].error.as_deref(), Some("connection closed"));
    assert_eq!(a.tabs[0].size, [0, 0]);
    assert_eq!(frame.lock().unwrap().size, [0, 0]);
}

#[test]
fn alt_graph_and_physical_control() {
    let (mut a, _) = App::boot();
    let mut rx = add(&mut a, 1);
    let ctrl_alt = M::CTRL | M::ALT;
    use Code::*;
    for (c, down) in [
        (AltRight, true),
        (KeyN, true),
        (KeyN, false),
        (KeyP, true),
        (KeyP, false),
        (AltRight, false),
    ] {
        key(&mut a, c, down, false, ctrl_alt);
    }
    for (code, down) in [
        (0x138, true),
        (49, true),
        (49, false),
        (25, true),
        (25, false),
        (0x138, false),
    ] {
        assert_eq!(rx.try_recv(), Ok(Input::Key(code, down)));
    }
    assert!(!a.settings);
    for (c, down) in [
        (ControlLeft, true),
        (AltRight, true),
        (KeyN, true),
        (KeyN, false),
        (AltRight, false),
        (ControlLeft, false),
    ] {
        key(&mut a, c, down, false, ctrl_alt);
    }
    for (code, down) in [
        (29, true),
        (0x138, true),
        (49, true),
        (49, false),
        (0x138, false),
        (29, false),
    ] {
        assert_eq!(rx.try_recv(), Ok(Input::Key(code, down)));
    }
    assert!(rx.try_recv().is_err());
}
#[test]
fn switch_tabs_mid_drag_and_hold() {
    let (mut a, _) = App::boot();
    let mut source = add(&mut a, 1);
    let mut dest = add(&mut a, 2);
    a.select(1);
    let _ = a.route(Message::Pointer(1, Input::Mouse(0x9000, 11, 12)));
    key(&mut a, Code::ControlLeft, true, false, M::CTRL);
    key(&mut a, Code::Tab, true, false, M::CTRL);
    assert_eq!(a.active, 2);
    for event in [
        Input::Mouse(0x9000, 11, 12),
        Input::Key(29, true),
        Input::Key(29, false),
        Input::Mouse(0x1000, 11, 12),
    ] {
        assert_eq!(source.try_recv(), Ok(event));
    }
    key(&mut a, Code::ControlLeft, true, true, M::CTRL);
    key(&mut a, Code::ControlLeft, false, false, M::empty());
    let _ = a.route(Message::Pointer(1, Input::Mouse(0x800, 0, 0)));
    assert!(dest.try_recv().is_err());
    assert!(source.try_recv().is_err());
}
#[test]
fn normal_keys_without_shell_capture_and_full_shortcuts_on_demand() {
    let (mut a, _) = App::boot();
    let mut rx = add(&mut a, 1);
    let mut second = add(&mut a, 2);
    a.select(1);
    let mods = M::CTRL | M::ALT | M::SHIFT;
    assert!(!a.capture);
    for (code, scan) in [(Code::KeyN, 49), (Code::Tab, 15), (Code::ControlLeft, 29)] {
        key(&mut a, code, true, false, M::empty());
        key(&mut a, code, false, false, M::empty());
        assert_eq!(rx.try_recv(), Ok(Input::Key(scan, true)));
        assert_eq!(rx.try_recv(), Ok(Input::Key(scan, false)));
    }
    for (code, mods) in [
        (Code::SuperLeft, M::LOGO),
        (Code::KeyD, M::LOGO),
        (Code::Tab, M::ALT),
        (Code::Escape, M::CTRL),
    ] {
        key(&mut a, code, true, false, mods);
        key(&mut a, code, false, false, M::empty());
    }
    assert!(rx.try_recv().is_err());
    let _ = a.route(Message::Pointer(1, Input::Mouse(0x800, 1, 2)));
    assert_eq!(rx.try_recv(), Ok(Input::Mouse(0x800, 1, 2)));
    key(&mut a, Code::F12, true, false, mods);
    key(&mut a, Code::F12, true, true, mods);
    assert!(a.capture);
    key(&mut a, Code::Tab, true, false, M::CTRL);
    assert_eq!(a.active, 1);
    assert_eq!(rx.try_recv(), Ok(Input::Key(15, true)));
    a.select(2);
    assert_eq!(rx.try_recv(), Ok(Input::Key(15, false)));
    key(&mut a, Code::SuperLeft, true, false, M::LOGO);
    assert_eq!(second.try_recv(), Ok(Input::Key(0x15b, true)));
    key(&mut a, Code::F12, true, false, mods);
    assert_eq!(second.try_recv(), Ok(Input::Key(0x15b, false)));
    assert!(!a.capture);
    key(&mut a, Code::F11, true, false, M::empty());
    assert!(a.full);
}
#[test]
fn virtual_f11_can_leave_fullscreen_during_capture() {
    let (mut app, _) = App::boot();
    let mut guest = add(&mut app, 1);
    app.capture = true;
    let _ = app.update(Message::Full);
    let key = Key::Named(iced::keyboard::key::Named::F11);
    // Wayland virtual keyboards may assign the first symbol code 1 (Esc).
    let physical_key = Physical::Code(Code::Escape);
    let _ = app.key(K::KeyPressed {
        key: key.clone(),
        modified_key: key.clone(),
        location: Location::Standard,
        physical_key,
        modifiers: M::empty(),
        repeat: false,
        text: None,
    });
    let _ = app.key(K::KeyReleased {
        key: key.clone(),
        modified_key: key,
        location: Location::Standard,
        physical_key,
        modifiers: M::empty(),
    });
    assert!(!app.full);
    assert!(app.capture);
    assert!(guest.try_recv().is_err());
}

#[test]
fn leave_fullscreen_in_either_capture_mode_without_leaking_keys() {
    let (mut a, _) = App::boot();
    let mut guest = add(&mut a, 1);
    for capture in [false, true] {
        a.capture = capture;
        for (code, mods) in [
            (Code::F11, M::empty()),
            (Code::Enter, M::CTRL | M::ALT),
            (Code::NumpadEnter, M::CTRL | M::ALT),
        ] {
            let _ = a.update(Message::Full);
            assert!(a.full);
            key(&mut a, code, true, false, mods);
            key(&mut a, code, true, true, mods);
            key(&mut a, code, false, false, M::empty());
            assert!(!a.full);
            assert_eq!(a.capture, capture);
            assert!(guest.try_recv().is_err());
        }
    }
    // Outside fullscreen F11 is still available to the guest during capture.
    key(&mut a, Code::F11, true, false, M::empty());
    key(&mut a, Code::F11, false, false, M::empty());
    assert_eq!(guest.try_recv(), Ok(Input::Key(87, true)));
    assert_eq!(guest.try_recv(), Ok(Input::Key(87, false)));
    assert!(!a.full);
}

#[test]
fn fullscreen_exit_balances_modifiers_and_preserves_altgr() {
    let (mut a, _) = App::boot();
    let mut guest = add(&mut a, 1);
    a.capture = true;
    let _ = a.update(Message::Full);
    let chord = M::CTRL | M::ALT;
    key(&mut a, Code::AltRight, true, false, chord);
    key(&mut a, Code::Enter, true, false, chord);
    key(&mut a, Code::Enter, false, false, chord);
    key(&mut a, Code::AltRight, false, false, M::empty());
    assert!(a.full);
    for (code, pressed) in [(0x138, true), (28, true), (28, false), (0x138, false)] {
        assert_eq!(guest.try_recv(), Ok(Input::Key(code, pressed)));
    }
    key(&mut a, Code::ControlLeft, true, false, M::CTRL);
    key(&mut a, Code::AltLeft, true, false, chord);
    key(&mut a, Code::Enter, true, false, chord);
    key(&mut a, Code::Enter, false, false, chord);
    key(&mut a, Code::AltLeft, false, false, M::CTRL);
    key(&mut a, Code::ControlLeft, false, false, M::empty());
    assert!(!a.full);
    for (code, pressed) in [(29, true), (56, true), (29, false), (56, false)] {
        assert_eq!(guest.try_recv(), Ok(Input::Key(code, pressed)));
    }
    assert!(guest.try_recv().is_err());
}

#[test]
fn f11_remains_local_over_settings_and_the_connection_form() {
    let (mut a, _) = App::boot();
    let mut guest = add(&mut a, 1);
    let _ = a.update(Message::Full);
    let _ = a.update(Message::Settings);
    key(&mut a, Code::F11, true, false, M::empty());
    assert!(!a.full && a.settings);
    let _ = a.update(Message::Settings);
    a.capture = true;
    let _ = a.update(Message::Full);
    let _ = a.update(Message::OpenNew);
    let _ = a.update(Message::Host("demo.local".into()));
    key(&mut a, Code::F11, true, false, M::empty());
    assert!(!a.full && a.form_open && a.form.server == "demo.local");
    assert!(guest.try_recv().is_err());
}

#[test]
fn only_the_focused_guest_can_replace_the_system_cursor() {
    use pointer::Cursor;
    let (mut a, _) = App::boot();
    let _one = add(&mut a, 1);
    let _two = add(&mut a, 2);
    a.tabs[0].cursor = Cursor::rgba([2, 2], [0, 0], &[255; 16]);
    a.tabs[1].cursor = Cursor::rgba([2, 2], [1, 1], &[128; 16]);
    assert!(matches!(a.cursor_for(&a.tabs[0]), Cursor::Default));
    assert!(matches!(a.cursor_for(&a.tabs[1]), Cursor::Bitmap(b) if b.hot == [1,1]));
    a.select(1);
    assert!(matches!(a.cursor_for(&a.tabs[0]), Cursor::Bitmap(b) if b.hot == [0,0]));
    assert!(matches!(a.cursor_for(&a.tabs[1]), Cursor::Default));
    let _ = a.update(Message::Settings);
    assert!(matches!(a.cursor_for(&a.tabs[0]), Cursor::Default));
    let _ = a.update(Message::Settings);
    a.focused = false;
    assert!(matches!(a.cursor_for(&a.tabs[0]), Cursor::Default));
}

#[test]
fn null_pointer_uses_local_arrow_by_default_and_never_hides_over_other_tiles() {
    use iced::{Point, Rectangle, mouse, widget::shader::Program};
    let (mut a, _) = App::boot();
    let _first = add(&mut a, 1);
    let _second = add(&mut a, 2);
    a.desk.layout = Layout::Grid;
    for t in &mut a.tabs {
        t.cursor = pointer::Cursor::Hidden;
    }
    let cursor = |app: &App, index: usize| {
        let tab = &app.tabs[index];
        let surface = screen::Surface {
            frame: tab.link.frame.clone(),
            id: tab.id,
            size: tab.size,
            cursor: app.cursor_for(tab),
            #[cfg(feature = "test-desktop")]
            test_cursor: false,
        };
        surface.mouse_interaction(
            &(),
            Rectangle::with_size(Size::new(800., 600.)),
            mouse::Cursor::Available(Point::new(100., 100.)),
        )
    };
    assert!(a.tiled());
    assert_eq!(cursor(&a, 1), mouse::Interaction::Idle);
    a.prefs.allow_cursor_hide = true;
    assert_eq!(cursor(&a, 1), mouse::Interaction::Hidden);
    assert_eq!(cursor(&a, 0), mouse::Interaction::Idle);
    let _ = a.update(Message::OpenNew);
    assert_eq!(cursor(&a, 1), mouse::Interaction::Idle);
    let _ = a.update(Message::HideForm);
    let _ = a.update(Message::Full);
    assert_eq!(cursor(&a, 1), mouse::Interaction::Hidden);
    a.prefs.allow_cursor_hide = false;
    assert_eq!(cursor(&a, 1), mouse::Interaction::Idle);
    let old: Preferences = serde_json::from_str(r#"{"reveal":true}"#).unwrap();
    assert!(!old.allow_cursor_hide);
}

#[test]
fn resize_delivers_last_size_and_ignores_fit() {
    let (mut a, _) = App::boot();
    a.prefs.hide_sidebar = false;
    let mut rx = add(&mut a, 1);
    a.size = Size::new(1400., 900.);
    a.schedule();
    a.size = Size::new(1545., 923.);
    a.schedule();
    a.adapt();
    assert!(rx.try_recv().is_err());
    a.resize_at = Some(std::time::Instant::now());
    a.adapt();
    assert_eq!(rx.try_recv(), Ok(Input::Resize(1320, 814)));
    a.current().unwrap().mode = Mode::Fit;
    a.size = Size::new(1000., 800.);
    a.resize_at = Some(std::time::Instant::now());
    a.adapt();
    assert!(rx.try_recv().is_err());
}

#[test]
fn mosaic_routes_only_to_the_clicked_guest() {
    let (mut a, _) = App::boot();
    let mut first = add(&mut a, 1);
    let mut other = add(&mut a, 2);
    let _ = a.work(Action::LayoutMode(Layout::Grid));
    a.select(1);
    key(&mut a, Code::ControlLeft, true, false, M::CTRL);
    let _ = a.route(Message::Pointer(2, Input::Mouse(0x800, 4, 5)));
    assert_eq!(a.active, 1);
    assert!(other.try_recv().is_err());
    let _ = a.route(Message::Pointer(2, Input::Mouse(0x9000, 6, 7)));
    assert_eq!(a.active, 2);
    assert!(a.tiled());
    assert_eq!(first.try_recv(), Ok(Input::Key(29, true)));
    assert_eq!(first.try_recv(), Ok(Input::Key(29, false)));
    assert_eq!(other.try_recv(), Ok(Input::Mouse(0x9000, 6, 7)));
    let _ = a.route(Message::Select(2));
    assert!(!a.tiled());
    let _ = a.route(Message::Pointer(1, Input::Mouse(0x9000, 2, 2)));
    assert_eq!(a.active, 2);
    assert!(first.try_recv().is_err());
}

#[test]
fn local_fields_never_send_text_to_the_desktop() {
    let (mut a, _) = App::boot();
    let mut guest = add(&mut a, 1);
    for field in [Field::Search, Field::Quick] {
        let _ = a.work(Action::Focus(field));
        key(&mut a, Code::KeyN, true, false, M::empty());
        key(&mut a, Code::KeyN, false, false, M::empty());
        key(&mut a, Code::Escape, true, false, M::empty());
        assert!(guest.try_recv().is_err());
        assert!(!a.local_input());
    }
    let _ = a.work(Action::QuickInput("dev.local:3390".into()));
    let _ = a.work(Action::QuickOpen);
    assert!(a.form_open && a.local_input());
    assert_eq!(a.active, 1);
    assert_eq!(a.form.server, "dev.local:3390");
    assert!(a.secret.is_empty());
}

#[test]
fn tab_menu_searches_all_profiles_without_leaking_input_or_changing_the_mosaic() {
    let (mut a, _) = App::boot();
    let mut first = add(&mut a, 1);
    let mut second = add(&mut a, 2);
    a.saved = vec![
        Profile {
            name: "Trabajo".into(),
            server: "uno.local".into(),
            ..Default::default()
        },
        Profile {
            name: "Oficina".into(),
            server: "dos.local:3390".into(),
            username: "Admin".into(),
            folder: "Soporte".into(),
            ..Default::default()
        },
    ];
    a.filter = "sin resultados".into();
    a.desk.scope = workspace::Scope::Favorites;
    a.capture = true;
    a.focused = true;
    key(&mut a, Code::ControlLeft, true, false, M::CTRL);
    let _ = a.update(Message::ShowTabMenu);
    assert!(a.local_input() && !a.form_open && a.tiled() && !a.desktop_focused());
    assert_eq!(a.desk.tab_menu.as_ref().unwrap().entries, [0, 1]);
    assert_eq!(second.try_recv(), Ok(Input::Key(29, true)));
    assert_eq!(second.try_recv(), Ok(Input::Key(29, false)));
    key(&mut a, Code::KeyA, true, false, M::empty());
    key(&mut a, Code::KeyA, false, false, M::empty());
    let _ = a.update(Message::Pointer(1, Input::Mouse(0x9000, 4, 5)));
    for q in [" OFI ", "dos.local", "3390", "soporte", "admin"] {
        let _ = a.update(Message::TabQuery(q.into()));
        assert_eq!(a.desk.tab_menu.as_ref().unwrap().entries, [1]);
    }
    key(&mut a, Code::Escape, true, false, M::empty());
    assert!(a.desk.tab_menu.is_none() && a.capture && a.desktop_focused() && a.tiled());
    assert_eq!(a.active, 2);
    assert_eq!(a.filter, "sin resultados");
    assert!(a.desk.scope == workspace::Scope::Favorites);
    assert!(first.try_recv().is_err() && second.try_recv().is_err());
}

#[test]
fn tab_menu_opens_the_right_profile_or_creates_one_only_when_chosen() {
    let (mut a, _) = App::boot();
    a.saved = vec![
        Profile {
            name: "A".into(),
            server: "one.local".into(),
            ..Default::default()
        },
        Profile {
            name: "B".into(),
            server: "two.local".into(),
            ..Default::default()
        },
    ];
    key(&mut a, Code::KeyT, true, false, M::COMMAND);
    key(&mut a, Code::ArrowDown, true, false, M::empty());
    key(&mut a, Code::Enter, true, false, M::empty());
    assert!(a.form_open && a.editing == Some(1) && a.desk.tab_menu.is_none());
    assert_eq!(a.form.server, "two.local");
    let _ = a.update(Message::HideForm);
    let _ = a.update(Message::ShowTabMenu);
    key(&mut a, Code::Tab, true, false, M::SHIFT);
    key(&mut a, Code::Enter, true, false, M::empty());
    assert!(a.form_open && a.editing.is_none() && a.form.server.is_empty());
    let _ = a.update(Message::HideForm);
    let _ = a.update(Message::ShowTabMenu);
    let _ = a.update(Message::TabQuery("inexistente".into()));
    assert!(a.desk.tab_menu.as_ref().unwrap().entries.is_empty() && !a.form_open);
    let _ = a.update(Message::CloseTabMenu);
    assert!(!a.local_input());
    let _guest = add(&mut a, 1);
    a.tabs[0].profile = a.saved[1].clone();
    a.select(HOME);
    let _ = a.update(Message::ShowTabMenu);
    let _ = a.update(Message::Work(Action::Browse(1)));
    assert_eq!((a.active, a.tabs.len()), (1, 1));
    assert!(!a.local_input());
    a.saved.clear();
    let _ = a.update(Message::ShowTabMenu);
    assert!(a.desk.tab_menu.as_ref().unwrap().entries.is_empty());
    let _ = a.update(Message::OpenNew);
    assert!(a.form_open && a.desk.tab_menu.is_none());
}

#[test]
fn connection_modal_keeps_the_mosaic_and_owns_the_keyboard() {
    let (mut a, _) = App::boot();
    let mut first = add(&mut a, 1);
    let mut second = add(&mut a, 2);
    let _ = a.work(Action::LayoutMode(Layout::Columns));
    a.select(2);
    a.capture = true;
    a.focused = true;
    key(&mut a, Code::ControlLeft, true, false, M::CTRL);
    let _ = a.update(Message::OpenNew);
    assert_eq!(second.try_recv(), Ok(Input::Key(29, true)));
    assert_eq!(second.try_recv(), Ok(Input::Key(29, false)));
    assert!(a.form_open && a.local_input() && !a.desktop_focused());
    let _ = a.update(Message::Host("sample.local".into()));
    let _ = a.update(Message::Password("example".into()));
    key(&mut a, Code::KeyN, true, false, M::empty());
    key(&mut a, Code::KeyN, false, false, M::empty());
    key(&mut a, Code::Tab, true, false, M::CTRL);
    let _ = a.update(Message::Select(1));
    let _ = a.update(Message::Pointer(1, Input::Mouse(0x9000, 4, 5)));
    let _ = a.update(Message::Work(Action::Show(workspace::Dialog::Folder)));
    assert!(a.desk.dialog == Some(workspace::Dialog::Folder));
    key(&mut a, Code::Escape, true, false, M::empty());
    assert!(a.form_open && a.desk.dialog.is_none());
    assert_eq!(a.form.server, "sample.local");
    key(&mut a, Code::Escape, true, false, M::empty());
    assert_eq!(a.active, 2);
    assert!(a.tiled() && a.desk.layout == Layout::Columns);
    assert!(a.secret.is_empty() && a.form.server.is_empty());
    assert!(!a.local_input() && a.capture && a.desktop_focused());
    assert!(first.try_recv().is_err() && second.try_recv().is_err());
    key(&mut a, Code::KeyN, true, false, M::empty());
    assert_eq!(second.try_recv(), Ok(Input::Key(49, true)));
}

#[test]
fn mosaic_resizes_all_adaptive_desktops_and_restores_single() {
    let (mut a, _) = App::boot();
    a.size = Size::new(1440., 900.);
    let mut first = add(&mut a, 1);
    let mut second = add(&mut a, 2);
    let mut third = add(&mut a, 3);
    let _ = a.work(Action::LayoutMode(Layout::Grid));
    let adapt = |a: &mut App| {
        a.resize_at = Some(std::time::Instant::now());
        a.adapt();
    };
    adapt(&mut a);
    assert_eq!(first.try_recv(), Ok(Input::Resize(592, 348)));
    assert_eq!(second.try_recv(), Ok(Input::Resize(592, 348)));
    assert_eq!(third.try_recv(), Ok(Input::Resize(1196, 348)));
    a.tabs[1].mode = Mode::Fit;
    let _ = a.work(Action::LayoutMode(Layout::Columns));
    adapt(&mut a);
    assert_eq!(first.try_recv(), Ok(Input::Resize(388, 740)));
    assert!(second.try_recv().is_err());
    assert_eq!(third.try_recv(), Ok(Input::Resize(388, 740)));
    let _ = a.work(Action::LayoutMode(Layout::Rows));
    adapt(&mut a);
    assert_eq!(first.try_recv(), Ok(Input::Resize(1196, 216)));
    assert_eq!(third.try_recv(), Ok(Input::Resize(1196, 216)));
    a.select(1);
    adapt(&mut a);
    assert!(first.try_recv().is_err() && second.try_recv().is_err() && third.try_recv().is_err());
    let _ = a.route(Message::Select(1));
    adapt(&mut a);
    assert_eq!(first.try_recv(), Ok(Input::Resize(1216, 792)));
    assert!(third.try_recv().is_err());
}
#[test]
fn profile_filter_respects_folder_and_recent_order() {
    use workspace::Scope;
    let (mut a, _) = App::boot();
    a.saved = vec![
        Profile {
            name: "Uno".into(),
            folder: "Dev".into(),
            last_used: 3,
            ..Default::default()
        },
        Profile {
            name: "Dos".into(),
            folder: "Dev".into(),
            last_used: 8,
            favorite: true,
            ..Default::default()
        },
        Profile {
            name: "Tres".into(),
            folder: "Oficina".into(),
            ..Default::default()
        },
    ];
    assert_eq!(a.matching(Scope::Recent), [1, 0]);
    a.filter = "DEV".into();
    assert_eq!(a.matching(Scope::All), [0, 1]);
    assert_eq!(a.matching(Scope::Favorites), [1]);
}

#[test]
fn opening_a_saved_connection_skips_the_editor_but_editing_never_connects() {
    let (mut a, _) = App::boot();
    let mut guest = add(&mut a, 1);
    a.saved.push(Profile {
        server: "demo.local".into(),
        username: "lab".into(),
        credential_id: Some(vault::new_id().unwrap()),
        ..Default::default()
    });
    let _ = a.update(Message::Open(0));
    assert!(a.form_open && a.remember_password && !a.account_busy);
    let _ = a.update(Message::HideForm);
    let _ = a.update(Message::Work(Action::Browse(0)));
    assert!(!a.form_open && a.account_busy && a.local_input());
    assert!(a.secret.is_empty() && a.editing == Some(0));
    key(&mut a, Code::KeyN, true, false, M::empty());
    assert!(guest.try_recv().is_err());
    let _ = a.update(Message::AccountDone(Err("Almacén bloqueado.")));
    assert!(a.form_open && !a.account_busy && a.remember_password);
    assert!(a.feedback.as_ref().is_some_and(|(_, err)| *err));
    assert_eq!(a.tabs.len(), 1);
    let _ = a.update(Message::HideForm);
    a.tabs[0].profile = a.saved[0].clone();
    a.select(HOME);
    let _ = a.update(Message::Work(Action::Browse(0)));
    assert_eq!(a.active, 1);
    assert!(!a.form_open && !a.account_busy);
}

#[test]
fn quick_connect_only_reuses_a_unique_saved_endpoint() {
    let saved = Profile {
        name: "Oficina".into(),
        server: "demo.local:3389".into(),
        username: "lab".into(),
        nla: true,
        credential_id: Some(vault::new_id().unwrap()),
        ..Default::default()
    };
    let other = Profile {
        username: "lab2".into(),
        ..saved.clone()
    };
    let no_key = Profile {
        credential_id: None,
        ..saved.clone()
    };
    let mut invalid = saved.clone();
    invalid.credential_id = Some("bad".into());
    for (profiles, query, direct) in [
        (vec![saved.clone()], "DEMO.LOCAL", true),
        (vec![saved.clone()], "Oficina", false),
        (vec![saved.clone()], "demo.local:3390", false),
        (vec![saved, other], "demo.local", false),
        (vec![no_key], "demo.local", false),
        (vec![invalid], "demo.local", false),
    ] {
        let (mut a, _) = App::boot();
        a.saved = profiles;
        let _ = a.update(Message::Work(Action::QuickInput(query.into())));
        let _ = a.update(Message::Work(Action::QuickOpen));
        assert_eq!(a.account_busy, direct);
        assert_eq!(a.form_open, !direct);
        assert!(a.secret.is_empty());
    }
}

#[test]
fn changing_destination_or_user_disarms_saved_access() {
    let (mut a, _) = App::boot();
    a.saved.push(Profile {
        server: "demo.local".into(),
        username: "lab".into(),
        nla: true,
        credential_id: Some(vault::new_id().unwrap()),
        ..Default::default()
    });
    let _ = a.update(Message::Open(0));
    assert!(a.remember_password && a.secret.is_empty());
    let _ = a.update(Message::Password("example".into()));
    let _ = a.update(Message::Host("other.local".into()));
    assert!(!a.remember_password && a.secret.is_empty() && a.form.credential_id.is_none());
    let _ = a.update(Message::Host("DEMO.local:3389".into()));
    assert!(a.remember_password);
    let _ = a.update(Message::SetNla(false));
    assert!(!a.remember_password && a.form.credential_id.is_none());
    let _ = a.update(Message::HideForm);
    let _ = a.update(Message::Open(0));
    let _ = a.update(Message::User("another".into()));
    assert!(!a.remember_password && a.form.credential_id.is_none());
    let _ = a.update(Message::Connect);
    assert!(!a.account_busy && a.tabs.is_empty());
}

#[test]
fn reject_challenge_and_ignore_wrong_tab() {
    let (mut a, _) = App::boot();
    let _input = add(&mut a, 1);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    a.tabs[0].cert = certificates::Challenge::review(&a.tabs[0].profile, "11".repeat(32), tx);
    let _ = a.update(Message::Trust(2, true));
    assert!(rx.try_recv().is_err());
    let _ = a.update(Message::RememberCertificate(1, true));
    let _ = a.update(Message::Trust(1, false));
    assert!(!rx.try_recv().unwrap());
    assert!(a.tabs.is_empty());
}

#[test]
fn clipboard_waits_for_the_right_guest_and_restores_modifiers() {
    let (mut a, _) = App::boot();
    let mut first = add(&mut a, 1);
    let mut second = add(&mut a, 2);
    a.select(1);
    a.sync_clipboard();
    let clip = a.tabs[0].link.clip.clone();
    clip.response(true); // empty initialization list
    assert!(clip.data().is_none());
    key(&mut a, Code::ControlLeft, true, false, M::CTRL);
    key(&mut a, Code::KeyV, true, false, M::CTRL);
    let ticket = clip.generation();
    let _ = a.route(Message::PasteRead(
        1,
        ticket,
        Some(Zeroizing::new("Á\n水".into())),
    ));
    key(&mut a, Code::KeyV, false, false, M::CTRL);
    key(&mut a, Code::ControlLeft, false, false, M::empty());
    for event in [
        Input::Key(29, true),
        Input::OfferClipboard,
        Input::Key(29, false),
    ] {
        assert_eq!(first.try_recv(), Ok(event));
    }
    assert!(first.try_recv().is_err() && second.try_recv().is_err());
    assert!(clip.advertise());
    clip.response(true);
    a.tabs[0].finish_paste();
    assert_eq!(
        &**clip.data().unwrap(),
        &[193, 0, 13, 0, 10, 0, 52, 108, 0, 0]
    );
    for event in [
        Input::Key(29, true),
        Input::Key(47, true),
        Input::Key(47, false),
        Input::Key(29, false),
    ] {
        assert_eq!(first.try_recv(), Ok(event));
    }
    clip.expire(ticket);
    assert!(clip.data().is_none());
    key(&mut a, Code::KeyV, true, false, M::CTRL);
    let stale = clip.generation();
    a.select(2);
    let _ = a.route(Message::PasteRead(
        1,
        stale,
        Some(Zeroizing::new("discard".into())),
    ));
    a.select(1);
    let _ = a.route(Message::PasteRead(
        1,
        stale,
        Some(Zeroizing::new("discard".into())),
    ));
    assert!(first.try_recv().is_err() && second.try_recv().is_err() && clip.data().is_none());
}

#[test]
fn remote_copy_and_sessions_without_cliprdr_use_guest_shortcuts() {
    let (mut a, _) = App::boot();
    let mut guest = add(&mut a, 1);
    a.sync_clipboard();
    for (code, scan) in [(Code::KeyV, 47), (Code::KeyC, 46), (Code::KeyV, 47)] {
        if code == Code::KeyC {
            a.tabs[0].link.clip.response(true);
        }
        key(&mut a, code, true, false, M::CTRL);
        key(&mut a, code, false, false, M::CTRL);
        assert_eq!(guest.try_recv(), Ok(Input::Key(scan, true)));
        assert_eq!(guest.try_recv(), Ok(Input::Key(scan, false)));
    }
    a.release();
    a.focused = false;
    key(&mut a, Code::KeyV, true, false, M::CTRL);
    assert!(guest.try_recv().is_err());
}
fn mouse_at(app: &mut App, id: window::Id, x: f32, y: f32) {
    let _ = app.update(Message::System(
        Event::Mouse(mouse::Event::CursorMoved {
            position: iced::Point::new(x, y),
        }),
        id,
    ));
}
fn release_tab(app: &mut App, id: window::Id) {
    let _ = app.update(Message::System(
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        id,
    ));
}
fn child(app: &mut App, id: window::Id, msg: Message) {
    let _ = app.update(Message::Child(id, Box::new(msg)));
}

#[test]
fn tab_click_escape_and_inside_drag_do_not_detach() {
    let mut a = App::empty(Preferences::default());
    let root = window::Id::unique();
    a.window = Some(root);
    let _one = add(&mut a, 1);
    let _two = add(&mut a, 2);
    mouse_at(&mut a, root, 430., 20.);
    let _ = a.update(Message::System(
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        root,
    ));
    mouse_at(&mut a, root, 432., 20.);
    release_tab(&mut a, root);
    assert_eq!(a.active, 1);
    let _ = a.update(Message::TabPress(2));
    mouse_at(&mut a, root, 500., 180.);
    release_tab(&mut a, root);
    assert!(a.windows.is_empty() && a.active == 1);
    let _ = a.update(Message::TabPress(2));
    mouse_at(&mut a, root, -50., 50.);
    assert!(a.dragging());
    key(&mut a, Code::Escape, true, false, M::empty());
    release_tab(&mut a, root);
    assert!(a.windows.is_empty() && a.active == 1 && !a.local_input());
}

#[test]
fn drag_and_return_across_scales_moves_the_live_channel_and_releases_keys() {
    let mut a = App::empty(Preferences::default());
    let root = window::Id::unique();
    a.window = Some(root);
    a.placement.origin = Some(iced::Point::new(-900., 100.));
    a.scale = 1.5;
    a.size = Size::new(900., 650.);
    let mut guest = add(&mut a, 1);
    a.capture = true;
    let frame = a.tabs[0].link.frame.clone();
    key(&mut a, Code::ControlLeft, true, false, M::CTRL);
    mouse_at(&mut a, root, 230., 20.);
    let _ = a.update(Message::TabPress(1));
    assert_eq!(guest.try_recv(), Ok(Input::Key(29, true)));
    assert_eq!(guest.try_recv(), Ok(Input::Key(29, false)));
    mouse_at(&mut a, root, 980., 20.);
    release_tab(&mut a, root);
    let id = *a.windows.keys().next().unwrap();
    assert!(a.tabs.is_empty() && a.active == HOME && !a.capture);
    assert!(a.windows[&id].capture && a.windows[&id].active == 1);
    assert!(Arc::ptr_eq(&frame, &a.windows[&id].tabs[0].link.frame));
    let _ = a.update(Message::System(
        Event::Window(window::Event::Moved(iced::Point::new(100., 200.))),
        id,
    ));
    let _ = a.update(Message::System(Event::Window(window::Event::Focused), id));
    child(&mut a, id, Message::Pointer(1, Input::Mouse(0x800, 30, 42)));
    assert_eq!(guest.try_recv(), Ok(Input::Mouse(0x800, 30, 42)));
    mouse_at(&mut a, id, 60., 20.);
    child(&mut a, id, Message::TabPress(1));
    mouse_at(&mut a, id, -50., 20.);
    release_tab(&mut a, id);
    assert_eq!(a.windows.len(), 1, "Missed the main window");
    mouse_at(&mut a, id, 60., 20.);
    child(&mut a, id, Message::TabPress(1));
    mouse_at(&mut a, id, -1340., -20.);
    release_tab(&mut a, id);
    assert!(a.windows.is_empty() && a.capture && a.active == 1);
    assert!(Arc::ptr_eq(&frame, &a.tabs[0].link.frame));
    child(&mut a, id, Message::Exit);
    assert!(
        a.confirm.is_none(),
        "Late events must not hit the main window"
    );
    key(&mut a, Code::KeyA, true, false, M::empty());
    assert_eq!(guest.try_recv(), Ok(Input::Key(30, true)));
}

#[test]
fn closing_a_window_returns_its_tab_and_disconnect_requires_confirmation() {
    let mut a = App::empty(Preferences::default());
    a.window = Some(window::Id::unique());
    let one = add(&mut a, 1);
    let two = add(&mut a, 2);
    a.saved.push(a.tabs[0].profile.clone());
    let _ = a.update(Message::Transfer(1));
    let first = *a.windows.keys().next().unwrap();
    let _ = a.update(Message::Transfer(2));
    let second = *a.windows.keys().find(|id| **id != first).unwrap();
    assert_eq!(a.all_tabs().count(), 2);
    let _ = a.update(Message::Switch);
    assert!(a.switcher);
    key(&mut a, Code::Enter, true, false, M::empty());
    assert!(!a.switcher && !a.form_open && a.windows.len() == 2);
    let _ = a.update(Message::Work(Action::Browse(0)));
    assert!(!a.form_open && a.tabs.is_empty() && a.windows.len() == 2);
    let _ = a.update(Message::Exit);
    assert_eq!(a.confirm, Some(HOME));
    let _ = a.update(Message::ConfirmExit(false));
    let _ = a.update(Message::System(
        Event::Window(window::Event::CloseRequested),
        second,
    ));
    assert_eq!(a.active, 2);
    child(&mut a, first, Message::Transfer(1));
    assert!(a.windows.is_empty() && a.active == 1);
    assert_eq!(a.tabs.iter().map(|t| t.id).collect::<Vec<_>>(), [1, 2]);
    assert!(!one.is_closed() && !two.is_closed());
    let _ = a.update(Message::Transfer(1));
    let id = *a.windows.keys().next().unwrap();
    child(&mut a, id, Message::Disconnect(1));
    assert_eq!(a.windows[&id].confirm, Some(1));
    assert!(!one.is_closed());
    child(&mut a, id, Message::ConfirmClose(true));
    assert!(one.is_closed() && !two.is_closed() && a.windows.is_empty());
}

#[test]
fn independent_window_focus_releases_only_its_own_guest() {
    let mut a = App::empty(Preferences::default());
    let root = window::Id::unique();
    a.window = Some(root);
    let mut one = add(&mut a, 1);
    let mut two = add(&mut a, 2);
    let _ = a.update(Message::Transfer(2));
    let id = *a.windows.keys().next().unwrap();
    let _ = a.update(Message::System(
        Event::Window(window::Event::Unfocused),
        root,
    ));
    let _ = a.update(Message::System(Event::Window(window::Event::Focused), id));
    let event = || {
        Event::Keyboard(K::KeyPressed {
            key: Key::Unidentified,
            modified_key: Key::Unidentified,
            physical_key: Physical::Code(Code::ControlLeft),
            location: Location::Standard,
            modifiers: M::CTRL,
            text: None,
            repeat: false,
        })
    };
    let _ = a.update(Message::System(event(), id));
    let _ = a.update(Message::System(event(), root));
    assert_eq!(two.try_recv(), Ok(Input::Key(29, true)));
    assert!(one.try_recv().is_err());
    let _ = a.update(Message::System(Event::Window(window::Event::Unfocused), id));
    assert_eq!(two.try_recv(), Ok(Input::Key(29, false)));
    let _ = a.update(Message::System(Event::Window(window::Event::Focused), root));
    let _ = a.update(Message::System(event(), root));
    assert_eq!(one.try_recv(), Ok(Input::Key(29, true)));
    assert!(two.try_recv().is_err());
}

#[test]
fn clipboard_directions_gate_both_transfers_without_disabling_guest_shortcuts() {
    use paste::Direction::*;
    for (direction, allowed_in, allowed_out) in [
        (Both, true, true),
        (ToRemote, false, true),
        (ToHost, true, false),
        (Off, false, false),
    ] {
        let mut a = App::empty(Preferences::default());
        let mut rx = add(&mut a, 1);
        let _ = a.update(Message::SessionClipboard(1, direction));
        let c = a.tabs[0].link.clip.clone();
        c.response(true);
        assert_eq!(c.remote_offer(true), allowed_in);
        c.received(None);
        key(&mut a, Code::KeyV, true, false, M::CTRL);
        let _ = a.update(Message::PasteRead(
            1,
            c.generation(),
            Some(Zeroizing::new("hello".into())),
        ));
        if allowed_out {
            assert_eq!(rx.try_recv(), Ok(Input::OfferClipboard));
            assert!(c.advertise());
            assert!(c.data().is_some());
            let _ = a.update(Message::SessionClipboard(1, Off));
            assert!(c.data().is_none());
        } else {
            assert_eq!(rx.try_recv(), Ok(Input::Key(47, true)));
            assert!(c.data().is_none() && !c.advertise());
        }
    }
}

#[test]
fn clipboard_follows_mosaic_focus_and_ignores_detached_background_windows() {
    let mut a = App::empty(Preferences::default());
    let root = window::Id::unique();
    a.window = Some(root);
    let _first = add(&mut a, 1);
    let _second = add(&mut a, 2);
    let one = a.tabs[0].link.clip.clone();
    let two = a.tabs[1].link.clip.clone();
    let _ = a.update(Message::Work(Action::LayoutMode(Layout::Grid)));
    assert!(a.tiled() && !one.remote_offer(true) && two.remote_offer(true));
    let _ = a.update(Message::Pointer(1, Input::Mouse(0x9000, 10, 10)));
    assert_eq!(a.active, 1);
    assert!(one.remote_offer(true));
    two.received(Some(&[65, 0, 0, 0]));
    assert!(two.take_incoming().is_none());
    let _ = a.update(Message::Settings);
    one.received(Some(&[65, 0, 0, 0]));
    assert!(!one.remote_offer(true) && one.take_incoming().is_none());
    let _ = a.update(Message::Settings);
    let _ = a.update(Message::Transfer(2));
    let id = *a.windows.keys().next().unwrap();
    assert!(one.remote_offer(true) && !two.remote_offer(true));
    let _ = a.update(Message::System(
        Event::Window(window::Event::Unfocused),
        root,
    ));
    let _ = a.update(Message::System(Event::Window(window::Event::Focused), id));
    one.received(Some(&[65, 0, 0, 0]));
    assert!(one.take_incoming().is_none());
    assert!(!one.remote_offer(true) && two.remote_offer(true));
    let _ = a.update(Message::System(Event::Window(window::Event::Unfocused), id));
    two.received(Some(&[65, 0, 0, 0]));
    assert!(two.take_incoming().is_none() && !two.remote_offer(true));
}

#[test]
fn custom_shortcut_and_held_mapping_keep_balanced_releases() {
    use bindings::{Command, Edit};
    let mut a = App::empty(Preferences::default());
    let mut guest = add(&mut a, 1);
    a.focused = true;
    a.settings = true;
    a.binding_editor = Edit::Listen(Command::Full);
    key(&mut a, Code::Tab, true, false, M::CTRL);
    assert_eq!(a.binding_editor, Edit::Conflict);
    a.binding_editor = Edit::Listen(Command::Full);
    key(&mut a, Code::F10, true, false, M::empty());
    a.binding_editor = Edit::Source;
    key(&mut a, Code::CapsLock, true, false, M::empty());
    key(&mut a, Code::ControlLeft, true, false, M::CTRL);
    let _ = a.update(Message::Settings);
    key(&mut a, Code::F10, true, false, M::empty());
    assert!(a.full);
    key(&mut a, Code::F10, false, false, M::empty());
    key(&mut a, Code::F11, true, false, M::empty());
    key(&mut a, Code::F11, false, false, M::empty());
    assert_eq!(guest.try_recv(), Ok(Input::Key(87, true)));
    assert_eq!(guest.try_recv(), Ok(Input::Key(87, false)));
    key(&mut a, Code::CapsLock, true, false, M::empty());
    key(&mut a, Code::ControlLeft, true, false, M::CTRL);
    a.prefs.bindings.remap.clear();
    key(&mut a, Code::CapsLock, false, false, M::CTRL);
    assert_eq!(guest.try_recv(), Ok(Input::Key(29, true)));
    assert!(guest.try_recv().is_err());
    key(&mut a, Code::ControlLeft, false, false, M::empty());
    assert_eq!(guest.try_recv(), Ok(Input::Key(29, false)));
    a.capture = true;
    key(&mut a, Code::F10, true, false, M::empty());
    assert!(!a.full);
    assert!(guest.try_recv().is_err());
}

#[test]
fn middle_button_sends_position_before_down_and_releases_once() {
    let mut a = App::empty(Preferences::default());
    let mut guest = add(&mut a, 1);
    a.focused = true;
    for flags in [0xc000, 0x4000, 0x4000] {
        let _ = a.route(Message::Pointer(1, Input::Mouse(flags, 12, 99)));
    }
    for flags in [0x0800, 0xc000, 0x4000] {
        assert_eq!(guest.try_recv(), Ok(Input::Mouse(flags, 12, 99)));
    }
    assert!(guest.try_recv().is_err())
}

#[test]
fn audio_follows_mosaic_tabs_and_detached_focus_with_independent_overrides() {
    use audio::Playback::*;
    let mut a = App::empty(Preferences::default());
    let root = window::Id::unique();
    a.window = Some(root);
    let _first = add(&mut a, 1);
    let _second = add(&mut a, 2);
    let one = a.tabs[0].link.audio.clone();
    let two = a.tabs[1].link.audio.clone();
    let _ = a.update(Message::Work(Action::LayoutMode(Layout::Grid)));
    assert!(a.tiled() && !one.enabled() && two.enabled());
    let _ = a.update(Message::Pointer(1, Input::Mouse(0x800, 4, 7)));
    assert!(!one.enabled() && two.enabled());
    let _ = a.update(Message::Pointer(1, Input::Mouse(0x9000, 4, 7)));
    assert!(one.enabled() && !two.enabled());
    let _ = a.update(Message::SessionAudio(1, Always));
    let _ = a.update(Message::Select(2));
    assert!(one.enabled() && two.enabled());
    let _ = a.update(Message::SessionAudio(2, Muted));
    assert!(one.enabled() && !two.enabled());
    let _ = a.update(Message::SessionAudio(2, Focused));
    let _ = a.update(Message::Select(1));
    let _ = a.update(Message::SessionAudio(1, Focused));
    let _ = a.update(Message::Transfer(2));
    let id = *a.windows.keys().next().unwrap();
    assert!(one.enabled() && !two.enabled());
    let _ = a.update(Message::System(
        Event::Window(window::Event::Unfocused),
        root,
    ));
    assert!(!one.enabled() && !two.enabled());
    let _ = a.update(Message::System(Event::Window(window::Event::Focused), id));
    assert!(!one.enabled() && two.enabled());
    child(&mut a, id, Message::SessionAudio(2, Muted));
    assert!(!one.enabled() && !two.enabled());
    child(&mut a, id, Message::Transfer(2));
    let _ = a.update(Message::System(Event::Window(window::Event::Focused), root));
    assert!(!one.enabled() && !two.enabled());
    let _ = a.update(Message::SessionAudio(2, Focused));
    assert!(two.enabled());
    drop(a);
    assert!(!two.enabled());
}

#[test]
fn audio_form_keeps_playback_but_resets_microphone_for_another_account() {
    let mut app = App::empty(Preferences::default());
    let _ = app.open_form(Profile::default(), None);
    assert_eq!(app.form.audio, audio::Playback::Focused);
    assert!(!app.form.microphone);
    let _ = app.update(Message::Host("guest.local".into()));
    let _ = app.update(Message::FormAudio(audio::Playback::Always));
    let _ = app.update(Message::FormMic(true));
    assert!(app.form.microphone);
    let _ = app.update(Message::User("guest".into()));
    assert!(!app.form.microphone);
    let _ = app.update(Message::FormMic(true));
    let _ = app.update(Message::Host("different.local".into()));
    assert!(!app.form.microphone);
    assert_eq!(app.form.audio, audio::Playback::Always);
}

#[test]
fn mosaic_revokes_inflight_images_and_file_blocks_even_after_refocus() {
    use ironrdp_cliprdr::pdu::FileDescriptor;
    use paste::{Format, Next};
    let mut app = App::empty(Preferences::default());
    let _first = add(&mut app, 1);
    let _second = add(&mut app, 2);
    let one = app.tabs[0].link.clip.clone();
    let two = app.tabs[1].link.clip.clone();
    one.capabilities(true);
    two.capabilities(true);
    let _ = app.update(Message::Work(Action::LayoutMode(Layout::Grid)));
    assert!(matches!(
        one.announce(Some(Format::Files(0xcace))),
        Next::Done
    ));
    assert!(matches!(
        two.announce(Some(Format::Files(0xcace))),
        Next::Format(0xcace)
    ));
    let Next::File(block) = two.receive(
        None,
        Some(&[FileDescriptor::new("sample").with_file_size(20)]),
    ) else {
        panic!()
    };
    let _ = app.update(Message::Pointer(1, Input::Mouse(0x9000, 10, 10)));
    assert!(matches!(
        one.announce(Some(Format::Png(0xcabb))),
        Next::Format(0xcabb)
    ));
    assert!(matches!(two.announce(Some(Format::Dib(8))), Next::Done));
    let _ = app.update(Message::Select(2));
    assert!(matches!(
        two.chunk(block.stream_id, Some(&[1; 20])),
        Next::Done
    ));
    assert!(two.take_media().is_none());
    let _ = app.update(Message::Select(1));
    one.receive(Some(&[1; 4]), None);
    assert!(one.take_media().is_none());
    let _ = app.update(Message::SessionClipboard(1, paste::Direction::ToRemote));
    assert!(matches!(
        one.announce(Some(Format::Png(0xcabb))),
        Next::Done
    ));
    let _ = app.update(Message::SessionClipboard(1, paste::Direction::ToHost));
    assert!(matches!(
        one.announce(Some(Format::Dib(8))),
        Next::Format(8)
    ));
    one.receive(Some(&[2; 4]), None);
    assert!(one.take_media().is_some());
}

#[test]
fn limits_follow_mosaic_focus_and_move_with_detached_session() {
    let mut a = App::empty(Preferences::default());
    let root = window::Id::unique();
    a.window = Some(root);
    let _first = add(&mut a, 1);
    let _second = add(&mut a, 2);
    let one = a.tabs[0].link.frame.clone();
    let two = a.tabs[1].link.frame.clone();
    let fps = || {
        (
            one.lock().unwrap().target_fps(),
            two.lock().unwrap().target_fps(),
        )
    };
    let _ = a.update(Message::Work(Action::LayoutMode(Layout::Grid)));
    assert_eq!(fps(), (10, 60));
    let _ = a.update(Message::SessionLimits(
        2,
        limits::Limits {
            fps: 30,
            background: 5,
            mbps: 2,
            ..Default::default()
        },
    ));
    assert_eq!(fps(), (10, 30));
    let _ = a.update(Message::Pointer(1, Input::Mouse(0x9000, 4, 7)));
    assert_eq!(fps(), (60, 5));
    let _ = a.update(Message::Transfer(2));
    let id = *a.windows.keys().next().unwrap();
    let _ = a.update(Message::System(
        Event::Window(window::Event::Unfocused),
        root,
    ));
    let _ = a.update(Message::System(Event::Window(window::Event::Focused), id));
    assert_eq!(fps(), (10, 30));
    child(&mut a, id, Message::Transfer(2));
    let _ = a.update(Message::System(Event::Window(window::Event::Focused), root));
    assert_eq!(fps(), (10, 30));
    assert_eq!(a.active().unwrap().profile.limits.mbps, 2);
}

#[test]
fn custom_workspace_recovers_ratios_focus_and_keeps_other_tabs() {
    let mut a = App::empty(Preferences::default());
    a.size = Size::new(1440., 900.);
    let mut input = vec![];
    for id in 1..=3 {
        input.push(add(&mut a, id));
        let p = Profile {
            name: format!("Test {id}"),
            server: format!("host{id}.invalid"),
            ..Profile::default()
        };
        a.tabs.last_mut().unwrap().profile = p.clone();
        a.saved.push(p);
    }
    a.select(2);
    let _ = a.work(Action::LayoutMode(Layout::Lead));
    let grid = a.desk.mosaic.grid.as_ref().unwrap();
    let iced::widget::pane_grid::Node::Split {
        id: horizontal, b, ..
    } = grid.layout()
    else {
        panic!()
    };
    let iced::widget::pane_grid::Node::Split { id: vertical, .. } = **b else {
        panic!()
    };
    for (split, ratio) in [(*horizontal, 0.71), (vertical, 0.33)] {
        let _ = a.update(Message::Work(Action::Split(
            iced::widget::pane_grid::ResizeEvent { split, ratio },
        )));
    }
    let expected = a.mosaic_regions();
    assert!(expected[&2].width > expected[&1].width * 2.);
    assert!(expected[&3].height > expected[&1].height * 1.9);
    let serialized = serde_json::to_string(&a.space_snapshot("Lab".into()).unwrap()).unwrap();
    assert!(!serialized.contains("password") && !serialized.contains("credential_id"));
    a.desk
        .spaces
        .items
        .push(serde_json::from_str(&serialized).unwrap());
    let _fourth = add(&mut a, 4);
    a.saved.reverse();
    let _ = a.update(Message::Work(Action::OpenSpace(0)));
    assert_eq!(a.active, 2);
    assert_eq!(a.mosaic_regions(), expected);
    assert_eq!(a.tabs.len(), 4);
    assert!(!a.tabs[3].link.frame.lock().unwrap().visible());
    let _ = a.update(Message::Select(1));
    let _ = a.update(Message::Work(Action::ResumeMosaic));
    assert_eq!(a.mosaic_regions(), expected);
    a.size = Size::new(1720., 1000.);
    a.schedule();
    let _ = a.work(Action::OpenSpace(0));
    let moved = a.mosaic_regions();
    assert!(moved[&2].width > expected[&2].width);
    assert!((moved[&2].width / a.grid_size().width - 0.71).abs() < 0.01);
    assert_eq!(a.tabs.len(), 4);
    let _ = a.work(Action::AllPanes);
    assert_eq!(a.mosaic_regions().len(), 4);
    a.saved[0].server = "replaced.invalid".into();
    let _ = a.work(Action::OpenSpace(0));
    assert_eq!(a.tabs.len(), 4);
    assert!(matches!(
        a.desk.dialog,
        Some(workspace::Dialog::MissingSpace(0))
    ));
}

#[test]
fn fixed_resolution_and_custom_fields_validate_before_connect() {
    use display::{Choice, Resolution};
    let mut a = App::empty(Preferences::default());
    let _ = a.open_form(
        Profile {
            server: "guest.invalid".into(),
            ..Default::default()
        },
        None,
    );
    let _ = a.update(Message::FormResolution(Choice::Custom));
    let _ = a.update(Message::Dimension(0, "".into()));
    assert!(a.validate().is_err());
    let _ = a.update(Message::Dimension(0, "1728".into()));
    let _ = a.update(Message::Dimension(1, "972".into()));
    let _ = a.update(Message::FormScaling(Mode::Stretch));
    let p = a.validate().unwrap();
    assert_eq!(
        p.resolution,
        Some(Resolution::new(1728, 972, true).unwrap())
    );
    a.close_form();
    let _ = a.open_form(p, None);
    assert_eq!(a.desk.custom_size, Some(["1728".into(), "972".into()]));
    let _ = a.update(Message::FormResolution(Choice::Fixed(1920, 1080)));
    let _ = a.update(Message::FormScaling(Mode::Fit));
    assert_eq!(a.validate().unwrap().resolution.unwrap().mode(), Mode::Fit);
    let _ = a.update(Message::FormResolution(Choice::Default));
    assert!(a.validate().unwrap().resolution.is_none());
}

#[test]
fn separator_drag_resizes_without_remote_input() {
    let mut app = App::empty(Preferences::default());
    app.size = Size::new(1440., 900.);
    let win = window::Id::unique();
    app.window = Some(win);
    let mut left = add(&mut app, 1);
    let mut right = add(&mut app, 2);
    let _ = app.work(Action::LayoutMode(Layout::Columns));
    let before = app.mosaic_regions()[&1];
    let point = iced::Point::new(
        app.sidebar_width() + before.width + 1.5 * workspace::TILE_GAP,
        180.,
    );
    let mouse = |e| Message::System(Event::Mouse(e), win);
    let _ = app.update(mouse(mouse::Event::CursorMoved { position: point }));
    let _ = app.update(mouse(mouse::Event::ButtonPressed(mouse::Button::Left)));
    assert!(app.desk.mosaic.dragging.is_some());
    let _ = app.update(mouse(mouse::Event::CursorMoved {
        position: iced::Point::new(point.x + 70., point.y),
    }));
    let _ = app.update(Message::Pointer(2, Input::Mouse(0x800, 10, 30)));
    let _ = app.update(mouse(mouse::Event::ButtonReleased(mouse::Button::Left)));
    assert!(app.desk.mosaic.dragging.is_none());
    assert_eq!(app.mosaic_regions()[&1].width, before.width + 70.);
    assert_eq!(app.active, 2);
    assert!(left.try_recv().is_err() && right.try_recv().is_err());
    app.resize_at = Some(std::time::Instant::now());
    app.adapt();
    assert!(matches!(left.try_recv(), Ok(Input::Resize(..))));
    assert!(matches!(right.try_recv(), Ok(Input::Resize(..))));
}

fn tile_mouse(app: &mut App, id: u64, x: f32, y: f32, press: bool) {
    let r = app.mosaic_regions()[&id];
    let win = app.window.unwrap();
    let left = app.sidebar_width() + workspace::TILE_GAP + r.x;
    let top = 2. * workspace::BAR + workspace::TILE_GAP + r.y;
    mouse_at(app, win, left + x, top + y);
    if press {
        let _ = app.update(Message::System(
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            win,
        ));
    }
}

#[test]
fn swap_tiles_keeps_live_channels_tab_order_focus_and_nested_ratios() {
    let mut a = App::empty(Preferences::default());
    let win = window::Id::unique();
    a.window = Some(win);
    a.size = Size::new(1440., 900.);
    let mut inputs = vec![];
    for id in 1..=5 {
        inputs.push(add(&mut a, id));
        let t = a.tabs.last_mut().unwrap();
        t.profile.name = format!("Lab {id}");
        t.profile.server = format!("lab{id}.invalid");
        a.saved.push(t.profile.clone());
    }
    let frames: Vec<_> = a.tabs.iter().map(|t| t.link.frame.clone()).collect();
    let _ = a.work(Action::LayoutMode(Layout::Lead));
    let before = a.mosaic_regions();
    tile_mouse(&mut a, 1, 38., 14., true);
    let _ = a.update(Message::System(Event::Mouse(mouse::Event::CursorLeft), win));
    tile_mouse(&mut a, 5, 80., 80., false);
    assert_eq!(a.desk.mosaic.tile_drag.unwrap().target, Some(5));
    let _ = a.update(Message::Pointer(5, Input::Mouse(0x800, 80, 80)));
    let _ = a.update(Message::Pointer(1, Input::Mouse(0x9000, 80, 80)));
    release_tab(&mut a, win);
    let mut expected = before.clone();
    expected.insert(1, before[&5]);
    expected.insert(5, before[&1]);
    assert_eq!(a.mosaic_regions(), expected);
    assert!(a.tiled() && a.desk.dialog.is_none() && a.active == 5);
    assert!(inputs.iter_mut().all(|rx| rx.try_recv().is_err()));
    assert!(a.resize_at.is_some());
    a.resize_at = Some(std::time::Instant::now());
    a.adapt();
    for (i, rx) in inputs.iter_mut().enumerate() {
        let (w, h) = a.region_target(expected[&(i as u64 + 1)]);
        assert_eq!(rx.try_recv(), Ok(Input::Resize(w, h)));
    }

    // An unnamed mosaic can be saved later, with the new order. One more
    // swap goes back to the initial arrangement without rebuilding the grid.
    let saved = a.space_snapshot("Lab".into()).unwrap();
    a.desk.spaces.items.push(saved);
    tile_mouse(&mut a, 5, 42., 16., true);
    tile_mouse(&mut a, 1, 50., 18., false);
    release_tab(&mut a, win);
    assert_eq!(a.mosaic_regions(), before);
    let _ = a.work(Action::OpenSpace(0));
    assert_eq!(a.mosaic_regions(), expected);
    assert_eq!(a.active, 5);
    assert!(a.tabs.iter().map(|t| t.id).eq(1..=5));
    for (tab, frame) in a.tabs.iter().zip(frames) {
        assert!(Arc::ptr_eq(&tab.link.frame, &frame));
    }
    // The unit test has no writable profile store. A failed autosave must
    // leave both the staged arrangement and the previous saved copy intact.
    tile_mouse(&mut a, 1, 35., 14., true);
    tile_mouse(&mut a, 5, 35., 58., false);
    release_tab(&mut a, win);
    assert!(a.desk.dialog == Some(workspace::Dialog::SaveSpace));
    assert_eq!(a.desk.space_name, "Lab");
    assert!(a.desk.error.is_some());
    assert_eq!(a.mosaic_regions(), before);
    let _ = a.work(Action::Cancel);
    let _ = a.work(Action::OpenSpace(0));
    assert_eq!(a.mosaic_regions(), expected);
    // Removing a member must not silently overwrite the saved set.
    a.dismiss(3);
    tile_mouse(&mut a, 1, 35., 14., true);
    tile_mouse(&mut a, 2, 60., 50., false);
    release_tab(&mut a, win);
    assert_eq!(a.desk.spaces.items[0].len(), 5);
    assert!(a.desk.dialog == Some(workspace::Dialog::SaveSpace));
    assert!(a.desk.space_name.is_empty() && a.desk.error.is_some());
}

#[test]
fn tile_drag_can_cancel_and_does_not_steal_clicks_from_the_desktop_or_controls() {
    let mut a = App::empty(Preferences::default());
    let win = window::Id::unique();
    a.window = Some(win);
    a.size = Size::new(1100., 800.);
    let mut left = add(&mut a, 1);
    let mut right = add(&mut a, 2);
    let _ = a.work(Action::LayoutMode(Layout::Rows));
    let before = a.mosaic_regions();
    for (x, y) in [(before[&1].width - 20., 16.), (60., 90.)] {
        tile_mouse(&mut a, 1, x, y, true);
        assert!(a.desk.mosaic.tile_drag.is_none());
        release_tab(&mut a, win);
    }
    for cancel in 0..5 {
        tile_mouse(&mut a, 1, 32., 16., true);
        tile_mouse(&mut a, 2, 120., 60., false);
        assert_eq!(a.desk.mosaic.tile_drag.unwrap().target, Some(2));
        match cancel {
            0 => key(&mut a, Code::Escape, true, false, M::empty()),
            1 => mouse_at(&mut a, win, -50., 80.),
            2 => tile_mouse(&mut a, 1, 60., 16., false),
            3 => {
                let _ = a.update(Message::System(Event::Mouse(mouse::Event::CursorLeft), win));
            }
            _ => {
                let _ = a.update(Message::System(
                    Event::Window(window::Event::Unfocused),
                    win,
                ));
            }
        }
        release_tab(&mut a, win);
        assert!(a.desk.mosaic.tile_drag.is_none() && a.windows.is_empty());
        assert!(a.tiled() && a.active == 2);
        assert_eq!(a.mosaic_regions(), before);
    }
    assert!(left.try_recv().is_err() && right.try_recv().is_err());
    tile_mouse(&mut a, 1, 35., 16., true);
    tile_mouse(&mut a, 1, 37., 16., false);
    release_tab(&mut a, win);
    assert!(!a.tiled() && a.active == 1);
}

#[test]
fn live_resolution_targets_only_the_active_tile_and_can_pin_without_disp() {
    use display::{Action as D, Choice, Resolution};
    let mut app = App::empty(Preferences::default());
    app.size = Size::new(1300., 820.);
    app.window = Some(window::Id::unique());
    app.focused = true;
    let mut left = add(&mut app, 1);
    let mut right = add(&mut app, 2);
    app.tabs[0].mode = Mode::Fit;
    let _ = app.work(Action::LayoutMode(Layout::Columns));
    let before = app.mosaic_regions();
    let frame = app.tabs[1].link.frame.clone();
    let edit = |a: &mut App, action| {
        let _ = a.update(Message::Screen(action));
    };
    edit(&mut app, D::Open);
    assert!(app.local_input() && !app.desktop_focused());
    let _ = app.update(Message::Pointer(1, Input::Mouse(0x9000, 1, 1)));
    key(&mut app, Code::Digit5, true, false, M::empty());
    edit(&mut app, D::Freeze);
    edit(&mut app, D::Scale(Mode::Native));
    edit(&mut app, D::Apply);
    assert!(app.desk.screen.as_ref().unwrap().applied);
    let t = &app.tabs[1];
    assert_eq!(t.mode, Mode::Native);
    assert_eq!(t.requested, (1280, 720));
    assert_eq!(t.profile.resolution.unwrap().mode(), Mode::Native);
    assert!(t.resizing.is_none());
    app.resize_at = Some(std::time::Instant::now());
    app.adapt();
    assert!(right.try_recv().is_err());
    edit(&mut app, D::Select(Choice::Custom));
    edit(&mut app, D::Dimension(0, "0".into()));
    edit(&mut app, D::Apply);
    assert_eq!(
        app.desk.screen.as_ref().unwrap().error,
        Some(Resolution::INVALID)
    );
    assert_eq!(app.tabs[1].mode, Mode::Native);
    edit(&mut app, D::Dimension(0, "1728".into()));
    edit(&mut app, D::Dimension(1, "972".into()));
    edit(&mut app, D::Scale(Mode::Stretch));
    edit(&mut app, D::Apply);
    assert_eq!(right.try_recv(), Ok(Input::Resize(1728, 972)));
    assert_eq!(app.active, 2);
    assert_eq!(app.tabs[1].mode, Mode::Stretch);
    assert_eq!(app.mosaic_regions(), before);
    assert!(Arc::ptr_eq(&app.tabs[1].link.frame, &frame));
    assert_eq!(frame.lock().unwrap().fixed_size, Some((1728, 972)));
    assert!(app.saved.is_empty());
    edit(&mut app, D::Select(Choice::Adaptive));
    edit(&mut app, D::Apply);
    let (w, h) = app.region_target(before[&2]);
    app.resize_at = Some(std::time::Instant::now());
    app.adapt();
    assert_eq!(right.try_recv(), Ok(Input::Resize(w, h)));
    assert!(left.try_recv().is_err());
    assert_eq!(app.tabs[1].mode, Mode::Adaptive);
    assert_eq!(frame.lock().unwrap().fixed_size, None);
    key(&mut app, Code::Escape, true, false, M::empty());
    assert!(app.desk.screen.is_none() && app.desktop_focused());
}

#[test]
fn detached_resolution_uses_the_parent_catalog_and_preserves_the_running_link() {
    use display::{Action as D, Choice};
    let mut root = App::empty(Preferences::default());
    let mut view = App::empty(Preferences::default());
    let win = window::Id::unique();
    view.window = Some(win);
    view.detached = true;
    let mut input = add(&mut view, 2);
    view.tabs[0].profile.server = "lab.invalid".into();
    root.saved.push(view.tabs[0].profile.clone());
    root.windows.insert(win, view);
    for action in [D::Open, D::Select(Choice::Fixed(1920, 1080)), D::Apply] {
        child(&mut root, win, Message::Screen(action));
    }
    assert_eq!(input.try_recv(), Ok(Input::Resize(1920, 1080)));
    root.unreadable = true;
    for action in [
        D::Select(Choice::Fixed(1024, 768)),
        D::Remember(true),
        D::Apply,
    ] {
        child(&mut root, win, Message::Screen(action));
    }
    let view = &root.windows[&win];
    assert!(view.desk.screen.as_ref().unwrap().error.is_some());
    assert_eq!(view.tabs[0].requested, (1920, 1080));
    assert!(root.saved[0].resolution.is_none() && input.try_recv().is_err());
    assert!(view.tabs[0].live());
}

#[test]
fn palette_search_preserves_shortcuts_and_never_types_into_the_guest() {
    use crate::commands::Action as A;
    let mut app = App::empty(Preferences::default());
    app.window = Some(window::Id::unique());
    let mut input = add(&mut app, 1);
    key(&mut app, Code::KeyP, true, false, M::CTRL | M::SHIFT);
    assert!(app.desk.commands.is_some() && app.local_input());
    let _ = app.update(Message::Commands(A::Filter("resolucion".into())));
    let menu = app.desk.commands.as_ref().unwrap();
    assert_eq!(menu.items.len(), 1);
    assert_eq!(menu.items[0].label, tr("Pantalla y resolución"));
    key(&mut app, Code::KeyH, true, false, M::empty());
    key(&mut app, Code::Escape, true, false, M::empty());
    assert!(input.try_recv().is_err() && !app.local_input());
    let mut legacy = serde_json::to_value(&app.prefs.bindings).unwrap();
    legacy["shortcuts"].as_array_mut().unwrap().pop();
    legacy["shortcuts"][0] = serde_json::json!([25, 5]);
    let keys: bindings::Bindings = serde_json::from_value(legacy).unwrap();
    assert_eq!(
        keys.lookup(Some(25), M::CTRL | M::SHIFT),
        Some(bindings::Command::Full)
    );
    assert_ne!(
        keys.label(bindings::Command::Palette),
        keys.label(bindings::Command::Full)
    );
}

#[test]
fn history_records_transitions_once_and_never_persists_server_text() {
    use crate::history::{Action as A, Kind};
    let mut a = App::empty(Preferences::default());
    let _input = add(&mut a, 1);
    a.tabs[0].profile.username = "private-login".into();
    a.tabs[0].profile.credential_id = Some("private-id".into());
    a.sync_history(true);
    a.sync_history(true);
    assert_eq!(a.history.entries.len(), 1);
    assert_eq!(a.history.entries[0].kind, Kind::Connected);
    a.tabs[0].error = Some("FreeRDP no pudo conectar (0x00020009). private-server-reply".into());
    a.sync_history(true);
    assert_eq!(a.history.entries[0].code, Some(0x00020009));
    assert!(
        !serde_json::to_string(&a.history.entries)
            .unwrap()
            .contains("private-")
    );
    let _ = a.history_action(A::Open);
    let _ = a.history_action(A::Clear);
    assert_eq!(a.history.entries.len(), 2);
    let _ = a.history_action(A::Confirm(true));
    a.sync_history(true);
    assert!(a.history.entries.is_empty());
}
