//! Opt-in, isolated UI regression. Only uses loopback fixtures and dummy profiles.
use super::*;
#[cfg(test)]
#[path = "audio_check.rs"]
mod audio_check;
#[path = "../../lab/rdp/src/fixture.rs"]
pub(super) mod fixture;
#[cfg(test)]
#[path = "gateway_check.rs"]
mod gateway_check;
#[cfg(windows)]
#[path = "windows_check.rs"]
pub mod native_check;
#[path = "paste_check.rs"]
mod paste_check;
use std::{fs, path::PathBuf, sync::atomic::Ordering};
// Optional 1080x800 test canvases, served on loopback only. Otherwise use
// the original R1 desktop area and the lab's moving blocks.
// The surrounding tabs, panels, dialogs and controls are always drawn by Iced.
fn test_canvas(id: u8) -> Option<std::sync::Arc<[u8]>> {
    let (path, width, height, skip) = if let Some(dir) = std::env::var_os("ZRC_TEST_CANVASES") {
        (
            PathBuf::from(dir).join(format!("guest-{id}.png")),
            1080,
            800,
            0,
        )
    } else if id == 1 || id == 4 {
        (PathBuf::from("docs/rdp/R1-captura.png"), 1440, 900, 100)
    } else {
        return None;
    };
    let file = fs::File::open(path).ok()?;
    let mut reader = png::Decoder::new(std::io::BufReader::new(file))
        .read_info()
        .ok()?;
    let mut bytes = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut bytes).ok()?;
    if (info.width, info.height) != (width, height) {
        return None;
    }
    let step = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        _ => return None,
    };
    let mut desktop = Vec::with_capacity(1080 * 800 * 4);
    for line in bytes
        .chunks_exact(width as usize * step)
        .skip(skip)
        .take(800)
    {
        for pixel in line.chunks_exact(step).take(1080) {
            desktop.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
        }
    }
    Some(desktop.into())
}
pub struct Test {
    dir: PathBuf,
    pair: Vec<(String, [u8; 32], fixture::Receiver)>,
    before: Vec<u64>,
    moved_serial: u64,
    #[cfg(windows)]
    pub(super) hidden_polls: usize,
    clipboard: [paste_check::Guest; 2],
    pub(super) copies: Vec<String>,
    check: Option<(std::net::TcpListener, Vec<Profile>)>,
}
#[derive(Clone)]
pub enum Step {
    Capture(u8),
    #[cfg(windows)]
    Win(usize),
    #[cfg(windows)]
    DropTab(bool),
    #[cfg(windows)]
    Memory(u8),
    Saved(u8, window::Screenshot),
}
fn later(i: u8) -> Job {
    Task::perform(
        tokio::time::sleep(Duration::from_millis(if matches!(i, 18 | 19) {
            4500
        } else if matches!(i, 0 | 2 | 7 | 15 | 16 | 20 | 28 | 29 | 51 | 52 | 66 | 78) {
            1100
        } else {
            450
        })),
        move |_| Message::Test(Step::Capture(i)),
    )
}

// Check the native rounded frame and the two-pixel active tab indicator.
fn check_strip(shot: &window::Screenshot) {
    let px = |logical: u32| (logical as f32 * shot.scale_factor).round() as usize;
    let pixel = |x: usize, y: usize| {
        let i = 4 * (y * shot.size.width as usize + x);
        &shot.rgba[i..i + 3]
    };
    let sidebar = shot.size.width as f32 / shot.scale_factor >= 1000.;
    let start = if sidebar { 224 } else { 30 };
    let highlighted = (start..(shot.size.width as f32 / shot.scale_factor) as u32 - 100)
        .filter(|&x| {
            let c = pixel(px(x), px(39));
            c[0] > 110 && c[2] > 185 && c[2] > c[1]
        })
        .count();
    assert!(
        highlighted > 65,
        "Active tab indicator too short ({highlighted})"
    );
    if sidebar {
        let pointer = pixel(px(29), px(24));
        assert!(
            pointer[1] > 170 && pointer[0] < 120 && pointer[2] < 200,
            "Mosaico logo missing from the Conexiones header"
        );
        assert_ne!(
            pixel(px(203), px(62)),
            pixel(px(215), px(100)),
            "Sidebar action must be visible"
        );
    }
    for (x, y) in [
        (0, 0),
        (shot.size.width - 1, 0),
        (0, shot.size.height - 1),
        (shot.size.width - 1, shot.size.height - 1),
    ] {
        let at = (y as usize * shot.size.width as usize + x as usize) * 4;
        assert_eq!(
            shot.rgba[at + 3],
            0,
            "The window must be transparent at its corners"
        );
    }
}

// Run the server workloads in a separate, short-lived test process so
// client working-set measurements exclude encoder and server allocations.
#[cfg(windows)]
pub fn memory_servers() {
    use std::io::Write;
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(tokio::task::LocalSet::new().run_until(async {
        let mut jobs = Vec::new();
        for id in 1..=4 {
            let mut receiver = fixture::Receiver::default();
            receiver.6 = Some((1920, 1080));
            let (addr, pin, job) = fixture::start(id, true, receiver).await.unwrap();
            println!("{}", serde_json::to_string(&(addr, pin)).unwrap());
            jobs.push(job);
        }
        std::io::stdout().flush().unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(65), async {
            for job in jobs {
                let _ = job.await;
            }
        })
        .await;
    }));
}

pub fn boot(mut app: App) -> (App, Job) {
    app.prefs = Preferences {
        mode: Mode::Fit,
        ..Default::default()
    };
    app.prefs.reveal = false;
    let dir = PathBuf::from(std::env::var_os("ZRC_TEST_OUTPUT").expect("test output"));
    fs::create_dir_all(&dir).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let clipboard: [paste_check::Guest; 2] = Default::default();
    let guests = clipboard.clone();
    std::thread::spawn(move || {
        #[cfg(windows)]
        if std::env::args().any(|v| v == "--memoria") {
            use std::{
                io::BufRead,
                os::windows::process::CommandExt,
                process::{Command, Stdio},
            };
            let mut child = Command::new(std::env::current_exe().unwrap())
                .arg("--memory-servers")
                .creation_flags(0x08000000)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let pipe = child.stdout.take().unwrap();
            for line in std::io::BufReader::new(pipe).lines().take(4) {
                let (addr, pin): (std::net::SocketAddr, [u8; 32]) =
                    serde_json::from_str(&line.unwrap()).unwrap();
                assert!(addr.ip().is_loopback());
                tx.send((addr.to_string(), pin, fixture::Receiver::default()))
                    .unwrap();
            }
            let _ = child.wait();
            return;
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(tokio::task::LocalSet::new().run_until(async {
            let mut tasks = vec![];
            for id in 1..=4 {
                let mut receiver = fixture::Receiver::default();
                receiver.2 = test_canvas(id);
                receiver.4 = id >= 3;
                let (addr, pin, job) = if id <= 2 {
                    fixture::start(id, true, receiver.clone()).await
                } else {
                    fixture::start_with_clipboard(
                        id,
                        true,
                        receiver.clone(),
                        Some(Box::new(guests[usize::from(id - 3)].clone())),
                    )
                    .await
                }
                .unwrap();
                tx.send((addr.to_string(), pin, receiver)).unwrap();
                tasks.push(job);
            }
            for job in tasks {
                let _ = job.await;
            }
        }));
    });
    app.saved = ["Archsway", "Voidlinux", "Windows", "Parrot"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| Profile {
            name: name.into(),
            server: format!("{}.local", name.to_lowercase()),
            engine: if i == 1 {
                Engine::IronRDP
            } else {
                Engine::FreeRDP
            },
            nla: i == 2,
            favorite: i < 2,
            folder: if i < 2 {
                "Desarrollo".into()
            } else {
                "Oficina".into()
            },
            ..Default::default()
        })
        .collect();
    app.test = Some(Test {
        dir,
        pair: (0..4).map(|_| rx.recv().unwrap()).collect(),
        before: vec![],
        moved_serial: 0,
        #[cfg(windows)]
        hidden_polls: 0,
        clipboard,
        copies: Vec::new(),
        check: None,
    });
    #[cfg(windows)]
    if native_check::enabled() {
        return (app, native_check::later(0));
    }
    #[cfg(windows)]
    if std::env::args().any(|v| v == "--memoria") {
        return (app, native_check::memory_step(0));
    }
    (app, later(0))
}
fn synthetic_paste(a: &mut App) -> Job {
    a.sync_clipboard();
    let t = a.active().unwrap();
    assert!(
        t.link.clip.ready(),
        "clipboard channel not ready: {:?}",
        t.profile.engine
    );
    // Discard the Iced read task. Supply synthetic text without accessing the OS clipboard.
    let _ = t
        .paste_key(keyboard::key::Code::KeyV, keyboard::Modifiers::CTRL, false)
        .unwrap();
    a.update(Message::PasteRead(
        t.id,
        t.link.clip.generation(),
        Some(Zeroizing::new(paste_check::SAMPLE.to_owned())),
    ))
}
pub fn advance(a: &mut App, step: Step) -> Job {
    #[cfg(windows)]
    if let Step::Win(i) = step {
        return native_check::step(a, i);
    }
    let Some(win) = a.window else { return later(0) };
    let (i, shot) = match step {
        #[cfg(windows)]
        Step::Memory(n) => return native_check::memory(a, n),
        #[cfg(windows)]
        Step::DropTab(returning) => {
            native_check::drop_tab(a, returning);
            return later(if returning { 52 } else { 51 });
        }
        Step::Capture(i) => {
            let win = if matches!(i, 51 | 53 | 59 | 80) {
                *a.windows
                    .keys()
                    .next()
                    .expect("Dragging the session should open a window")
            } else {
                win
            };
            return window::screenshot(win).map(move |s| Message::Test(Step::Saved(i, s)));
        }
        Step::Saved(i, shot) => (i, shot),
        #[cfg(windows)]
        Step::Win(_) => unreachable!(),
    };
    let dir = a.test.as_ref().unwrap().dir.clone();
    let mut encoder = png::Encoder::new(
        fs::File::create(dir.join(format!("screen-{i}.png"))).unwrap(),
        shot.size.width,
        shot.size.height,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&shot.rgba)
        .unwrap();
    if matches!(i, 0 | 1 | 2 | 6 | 7 | 8 | 11 | 13) {
        check_strip(&shot);
    }
    if matches!(i, 4 | 12) {
        assert_eq!(shot.rgba[3], 255, "Full-size surfaces are rectangular")
    }
    if matches!(i, 43 | 29 | 51 | 52 | 53 | 21 | 22 | 15 | 16 | 18 | 19 | 6) {
        for (_, _, guest) in &a.test.as_ref().unwrap().pair[..2] {
            assert!(guest.complete(), "Unexpected keyboard sequence by step {i}");
        }
    }
    let next = match i {
        0 => {
            let _ = a.update(Message::Settings);
            let _ = a.update(Message::Updates(updates::Action::Open));
            return later(90);
        }
        90 => {
            assert!(a.updates.open);
            let _ = a.update(Message::Updates(updates::Action::Back));
            let _ = a.update(Message::SetAppearance(Appearance::Light));
            return later(54);
        }
        54 => {
            assert_eq!(tr("Configuración"), "Configuración");
            assert!(locale::light());
            let _ = a.update(Message::SetLanguage(Language::En));
            return later(55);
        }
        55 => {
            assert_eq!(tr("Configuración"), "Settings");
            let saved = Preferences::load();
            assert_eq!(saved.appearance, Appearance::Light);
            assert_eq!(saved.language, Language::En);
            let _ = a.update(Message::Updates(updates::Action::Open));
            return later(91);
        }
        91 => {
            let _ = a.update(Message::Updates(updates::Action::Back));
            let _ = a.update(Message::Binding(bindings::Edit::List));
            return later(64);
        }
        64 => {
            let _ = a.update(Message::Binding(bindings::Edit::Listen(
                bindings::Command::Full,
            )));
            a.record_binding(68, keyboard::Modifiers::empty());
            let _ = a.update(Message::Binding(bindings::Edit::Source));
            a.record_binding(58, keyboard::Modifiers::empty());
            a.record_binding(29, keyboard::Modifiers::empty());
            let saved = Preferences::load();
            assert_eq!(saved.bindings.label(bindings::Command::Full), "F10");
            assert_eq!(saved.bindings.remap.get(&58), Some(&29));
            return later(65);
        }
        65 => {
            let _ = a.update(Message::Binding(bindings::Edit::Reset));
            let _ = a.update(Message::Settings);
            return later(56);
        }
        56 => return Task::batch([a.update(Message::OpenNew), later(57)]),
        57 => {
            let _ = a.update(Message::FormResolution(display::Choice::Custom));
            let _ = a.update(Message::Dimension(0, "1728".into()));
            let _ = a.update(Message::Dimension(1, "1080".into()));
            let _ = a.update(Message::FormScaling(Mode::Stretch));
            use templates::Action as T;
            for item in [
                T::Edit(templates::Mode::New),
                T::Name("Workstation".into()),
                T::Submit,
            ] {
                let _ = a.update(Message::Template(item));
            }
            let _ = a.update(Message::FormResolution(display::Choice::Adaptive));
            let _ = a.update(Message::Template(T::Select(templates::Choice::Named(
                "Workstation".into(),
            ))));
            assert_eq!(a.form.resolution.unwrap().width, 1728);
            assert_eq!(a.form.resolution.unwrap().mode(), Mode::Stretch);
            let _ = a.update(Message::Work(Action::SetFolder("Oficina".into())));
            for item in [T::Edit(templates::Mode::SetFolder), T::Submit] {
                let _ = a.update(Message::Template(item));
            }
            assert!(a.form.follow_folder);
            assert!(templates::Book::load().has_folder("Oficina"));
            return later(71);
        }
        71 => {
            let _ = a.update(Message::HideForm);
            let _ = a.update(Message::Settings);
            let _ = a.update(Message::SetAppearance(Appearance::Dark));
            return later(58);
        }
        58 => {
            assert!(!locale::light() && locale::english());
            let _ = a.update(Message::SetLanguage(Language::Es));
            let _ = a.update(Message::Settings);
            return Task::batch([a.update(Message::ShowTabMenu), later(47)]);
        }
        47 => {
            assert!(!a.form_open && a.local_input());
            assert_eq!(a.desk.tab_menu.as_ref().unwrap().entries.len(), 4);
            return Task::batch([a.update(Message::TabQuery("oficina".into())), later(48)]);
        }
        48 => {
            assert_eq!(a.desk.tab_menu.as_ref().unwrap().entries, [2, 3]);
            return Task::batch([a.update(Message::OpenNew), later(30)]);
        }
        30 => {
            assert!(a.form_open && a.active == HOME && a.local_input());
            let _ = a.update(Message::HideForm);
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let test = Profile {
                server: listener.local_addr().unwrap().to_string(),
                name: "Comprobación local".into(),
                ..blank()
            };
            let saved = std::mem::replace(&mut a.saved, vec![test]);
            a.test.as_mut().unwrap().check = Some((listener, saved));
            return Task::batch([a.update(Message::CheckNow), later(27)]);
        }
        27 => {
            assert_eq!(a.status(&a.saved[0]), availability::Status::Available);
            a.saved.clear();
            return later(33);
        }
        33 => {
            assert!(a.saved.is_empty() && !a.form_open);
            let (_, saved) = a.test.as_mut().unwrap().check.take().unwrap();
            a.saved = saved;
            a.monitor.reset();
            a.saved[0].name = "Administración de la estación de trabajo de desarrollo".into();
            a.saved[0].server = "equipo-desarrollo-01.interno.example:3389".into();
            return Task::batch([window::resize(win, Size::new(780., 540.)), later(8)]);
        }
        8 => return Task::batch([a.update(Message::ShowTabMenu), later(50)]),
        50 => {
            assert!(a.desk.tab_menu.is_some() && !a.form_open);
            return Task::batch([a.update(Message::Work(Action::Browse(0))), later(31)]);
        }
        31 => {
            assert!(a.form_open && a.editing == Some(0));
            let _ = a.update(Message::HideForm);
            a.saved[2].username = r"LAB\demo".into();
            a.saved[2].credential_id = Some(vault::new_id().unwrap());
            return Task::batch([a.update(Message::Open(2)), later(34)]);
        }
        34 => {
            assert!(a.form_open && a.remember_password && a.secret.is_empty());
            let _ = a.update(Message::HideForm);
            #[cfg(windows)]
            {
                // An isolated random reference with no entry must return to the
                // editor, never start an empty-password session.
                let open = a.update(Message::Work(Action::Browse(2)));
                assert!(a.account_busy && !a.form_open);
                return open.chain(later(46));
            }
            #[cfg(not(windows))]
            return later(46);
        }
        46 => {
            #[cfg(windows)]
            {
                assert!(a.tabs.is_empty() && a.form_open && !a.account_busy);
                assert!(a.feedback.as_ref().is_some_and(|(_, error)| *error));
                let _ = a.update(Message::HideForm);
            }
            a.saved[2].username.clear();
            a.saved[2].credential_id = None;
            return Task::batch([a.update(Message::Search), later(23)]);
        }
        23 => {
            assert!(a.desk.drawer && a.local_input());
            a.leave_editor();
            let file = dir.join("demo.rdp");
            fs::write(&file, "full address:s:demo.local:3389\nusername:s:demo\n").unwrap();
            let _ = a.update(Message::System(
                Event::Window(window::Event::FileDropped(file)),
                win,
            ));
            assert_eq!(a.desk.pending.len(), 1);
            return later(24);
        }
        24 => {
            let _ = a.update(Message::Work(Action::TransferTab(
                workspace::Dialog::Export,
            )));
            assert!(a.desk.pending.is_empty() && a.desk.file_path.is_empty());
            assert_eq!(a.desk.export.selected.len(), 4);
            let _ = a.update(Message::Work(Action::ExportOne(3)));
            return later(35);
        }
        35 => {
            assert_eq!(a.desk.export.selected.len(), 3);
            let _ = a.update(Message::Work(Action::FilePath(
                dir.join("seleccion.json").display().to_string(),
            )));
            return Task::batch([a.update(Message::Work(Action::Submit)), later(36)]);
        }
        36 => {
            let path = a.desk.export.completed.as_ref().expect("JSON export");
            let restored = profiles::import(path, &[]).unwrap();
            assert_eq!(restored.len(), 3);
            assert!(restored[0].favorite && restored[1].engine == Engine::IronRDP);
            let _ = a.update(Message::Work(Action::Cancel));
            let _ = a.update(Message::Work(Action::Show(workspace::Dialog::Export)));
            let _ = a.update(Message::Work(Action::ExportFormat(profiles::Format::Rdp)));
            let _ = a.update(Message::Work(Action::ExportOne(0)));
            let _ = a.update(Message::Work(Action::ExportOne(2)));
            assert_eq!(a.desk.export.selected.len(), 1);
            let _ = a.update(Message::Work(Action::FilePath(
                dir.join("equipo.rdp").display().to_string(),
            )));
            return later(37);
        }
        37 => {
            return Task::batch([a.update(Message::Work(Action::Submit)), later(38)]);
        }
        38 => {
            let path = a.desk.export.completed.clone().expect("RDP export");
            assert_eq!(
                profiles::import(&path, &[]).unwrap()[0].server,
                "windows.local:3389"
            );
            let _ = a.update(Message::Work(Action::TransferTab(
                workspace::Dialog::Import,
            )));
            let _ = a.update(Message::Work(Action::FilePath(path)));
            let _ = a.update(Message::Work(Action::Submit));
            assert!(
                a.desk.pending.is_empty() && a.desk.error.is_some(),
                "No duplicates on import"
            );
            // Restore through the same preview/commit path as the user in our isolated catalog.
            let original = std::mem::take(&mut a.saved);
            let _ = a.preview_import(dir.join("seleccion.json").display().to_string());
            assert_eq!(a.desk.pending.len(), 3);
            assert!(a.saved.is_empty());
            let _ = a.update(Message::Work(Action::Submit));
            assert!(a.desk.dialog.is_none() && a.saved.len() == 3);
            let stored: Vec<Profile> =
                serde_json::from_slice(&fs::read(dir.join("perfiles.json")).unwrap()).unwrap();
            assert_eq!(stored.len(), 3);
            assert_eq!(stored[0].folder, "Desarrollo");
            assert!(stored[0].favorite && stored[2].nla && stored[1].engine == Engine::IronRDP);
            a.saved = original;
            let _ = a.update(Message::Work(Action::Show(workspace::Dialog::Import)));
            let _ = a.update(Message::Work(Action::TransferTab(workspace::Dialog::Sync)));
            assert!(a.desk.dialog == Some(workspace::Dialog::Sync));
            let _ = a.update(Message::Sync(sync::Action::Folder(
                dir.display().to_string(),
            )));
            let _ = a.update(Message::Sync(sync::Action::Phrase(Zeroizing::new(
                "isolated fixture phrase".into(),
            ))));
            return Task::batch([a.update(Message::Sync(sync::Action::Compare)), later(85)]);
        }
        85 => {
            if a.desk.sync.busy {
                return later(85);
            }
            assert!(a.desk.sync.plan.is_some(), "{:?}", a.desk.error);
            assert!(!dir.join("zRemoteClient.zrcsync").exists());
            return Task::batch([a.update(Message::Sync(sync::Action::Apply)), later(86)]);
        }
        86 => {
            if a.desk.sync.busy {
                return later(86);
            }
            assert!(
                a.desk.sync.done && a.desk.sync.pass.is_empty(),
                "{:?}",
                a.desk.error
            );
            assert!(
                fs::read(dir.join("zRemoteClient.zrcsync"))
                    .unwrap()
                    .starts_with(b"ZRCSYNC1")
            );
            let _ = a.update(Message::Work(Action::Cancel));
            let _ = a.update(Message::Filter("inexistente".into()));
            let _ = a.update(Message::OpenNew);
            let _ = a.update(Message::Connect);
            assert!(a.feedback.as_ref().is_some_and(|(_, err)| *err));
            return Task::batch([window::resize(win, Size::new(820., 620.)), later(9)]);
        }
        9 => {
            assert!(a.form_open);
            let _ = a.update(Message::HideForm);
            a.saved[0].name = "Archsway".into();
            a.saved[0].server = "archsway.local".into();
            a.filter.clear();
            a.feedback = None;
            return later(1);
        }
        1 => {
            for j in 0..2 {
                let mut profile = a.saved[j].clone();
                let (addr, _, _) = &a.test.as_ref().unwrap().pair[j];
                profile.server = addr.clone();
                profile.username = "lab".into();
                profile.last_used = j as u64 + 1;
                a.saved[j] = profile.clone();
                if j == 1 {
                    // Simulate a previously accepted, different certificate at this endpoint.
                    let (tx, _) = std::sync::mpsc::sync_channel(1);
                    let old =
                        certificates::Challenge::review(&profile, vec!["A5"; 32].join(":"), tx)
                            .unwrap();
                    old.save(&profile).unwrap();
                }
            }
            #[cfg(windows)]
            {
                // Exercise the actual Save button and OS vault with a disposable
                // profile bound to the loopback server of this test run.
                let _ = a.update(Message::Open(0));
                let _ = a.update(Message::Password("fixture-only".into()));
                let _ = a.update(Message::RememberPassword(true));
                return a.update(Message::Save).chain(later(44));
            }
            #[cfg(not(windows))]
            {
                a.spawn(a.saved[0].clone(), Zeroizing::default(), None);
                return later(45);
            }
        }
        #[cfg(windows)]
        44 => {
            assert!(a.secret.is_empty() && !a.account_busy);
            let key = vault::key(&a.saved[0]).unwrap();
            let _ = a.update(Message::HideForm);
            // Reload only the isolated test catalog, as after a restart.
            let data = fs::read(dir.join("perfiles.json")).unwrap();
            assert!(!String::from_utf8_lossy(&data).contains("fixture-only"));
            a.saved = serde_json::from_slice(&data).unwrap();
            assert_eq!(vault::key(&a.saved[0]), Some(key));
            let _ = a.update(Message::ShowTabMenu);
            let open = a.update(Message::Work(Action::Browse(0)));
            assert!(
                a.desk.tab_menu.is_none() && !a.form_open && a.account_busy && a.secret.is_empty()
            );
            return open.chain(later(45));
        }
        45 => {
            #[cfg(windows)]
            {
                vault::delete(&vault::key(&a.saved[0]).unwrap()).unwrap();
                a.saved[0].credential_id = None;
                assert!(a.saved[0].last_used > 1);
            }
            assert!(!a.form_open && !a.account_busy && a.tabs.len() == 1);
            a.spawn(a.saved[1].clone(), Zeroizing::default(), None);
            a.select(1);
            return Task::batch([window::resize(win, Size::new(1440., 900.)), later(7)]);
        }
        7 => {
            let _ = a.update(Message::Select(1));
            let _ = a.update(Message::RememberCertificate(1, true));
            return later(25);
        }
        25 => {
            let _ = a.update(Message::Select(2));
            return later(26);
        }
        26 => {
            // Accept only the certificates generated by this run's loopback servers.
            for idx in 0..2 {
                a.select(idx as u64 + 1);
                let expected = a.test.as_ref().unwrap().pair[idx]
                    .1
                    .iter()
                    .map(|b| format!("{b:02X}"))
                    .collect::<Vec<_>>()
                    .join(":");
                let Some(challenge) = &a.active().unwrap().cert else {
                    fs::write(
                        dir.join("failure.txt"),
                        "No certificate challenge from local fixture",
                    )
                    .unwrap();
                    return iced::exit();
                };
                assert_eq!(expected, challenge.fingerprint);
                assert_eq!(challenge.remember, idx == 0);
                assert_eq!(challenge.previous.is_some(), idx == 1);
                let id = a.active;
                let _ = a.update(Message::RememberCertificate(id, idx == 0));
                let _ = a.update(Message::Trust(id, true));
                let profile = &a.active().unwrap().profile;
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                let replay = certificates::Challenge::review(profile, expected.clone(), tx);
                assert_eq!(replay.is_none(), idx == 0);
                assert_eq!(rx.try_recv().ok(), (idx == 0).then_some(true));
                let (tx, _) = std::sync::mpsc::sync_channel(1);
                let changed =
                    certificates::Challenge::review(profile, "00".repeat(32), tx).unwrap();
                assert_eq!(
                    changed.previous,
                    Some(if idx == 0 {
                        expected
                    } else {
                        vec!["A5"; 32].join(":")
                    })
                );
                assert!(!changed.remember);
            }
            a.select(1);
            a.desk.layout = Layout::Single;
            a.panel = true;
            return later(2);
        }
        2 => {
            return Task::batch([
                operation::snap_to(
                    "session-controls",
                    iced::widget::scrollable::RelativeOffset { x: 0., y: 1. },
                ),
                later(66),
            ]);
        }
        66 => {
            if !a.tabs.iter().all(Tab::live) {
                fs::write(
                    dir.join("failure.txt"),
                    format!(
                        "{:?}",
                        a.tabs
                            .iter()
                            .map(|t| (&t.error, t.size, t.cert.is_some()))
                            .collect::<Vec<_>>()
                    ),
                )
                .unwrap();
                return iced::exit();
            }
            for t in &a.tabs {
                assert!(
                    matches!(t.cursor, pointer::Cursor::Hidden),
                    "{:?} missed HidePointer",
                    t.profile.engine
                );
            }
            a.test.as_mut().unwrap().before = a
                .tabs
                .iter()
                .map(|t| t.link.frame.lock().unwrap().serial)
                .collect();
            for id in [1, 2] {
                a.select(id);
                a.focused = true;
                assert!(
                    !matches!(a.cursor_for(a.active().unwrap()), pointer::Cursor::Hidden),
                    "The local arrow must survive HidePointer"
                );
                a.prefs.allow_cursor_hide = true;
                assert!(
                    matches!(a.cursor_for(a.active().unwrap()), pointer::Cursor::Hidden),
                    "Server-controlled cursor must be opt-in"
                );
                a.prefs.allow_cursor_hide = false;
                for code in fixture::EVENTS {
                    use keyboard::{
                        Event, Key, Location, Modifiers,
                        key::{Code, Physical},
                    };
                    let physical_key = Physical::Code(match code & 511 {
                        0x1d => Code::ControlLeft,
                        0x138 => Code::AltRight,
                        0x31 => Code::KeyN,
                        _ => unreachable!(),
                    });
                    let key = Key::Unidentified;
                    let modified_key = Key::Unidentified;
                    let modifiers = Modifiers::empty();
                    let location = Location::Standard;
                    let _ = a.key(if code & 512 == 0 {
                        Event::KeyPressed {
                            physical_key,
                            key,
                            modified_key,
                            location,
                            modifiers,
                            repeat: false,
                            text: None,
                        }
                    } else {
                        Event::KeyReleased {
                            physical_key,
                            key,
                            modified_key,
                            location,
                            modifiers,
                        }
                    });
                }
                let _ = a.update(Message::Pointer(id, Input::Mouse(0x800, 120, 90)));
                let _ = a.update(Message::Pointer(id, Input::Mouse(0x9000, 120, 90)));
                let _ = a.update(Message::Pointer(id, Input::Mouse(0x1000, 120, 90)));
                let _ = a.update(Message::Pointer(id, Input::Mouse(0xc000, 137, 96)));
                let _ = a.update(Message::Pointer(id, Input::Mouse(0x4000, 137, 96)));
            }
            a.panel = false;
            a.select(1);
            for (_, _, server) in &a.test.as_ref().unwrap().pair[..2] {
                server.5.store(1, Ordering::Release);
            }
            return later(40);
        }
        40..=42 => {
            let text = i != 41;
            let color: [u8; 4] = if text {
                [255, 155, 52, 255]
            } else {
                [49, 218, 240, 255]
            };
            for t in &a.tabs {
                let pointer::Cursor::Bitmap(image) = &t.cursor else {
                    panic!("{:?} did not deliver shape {i}", t.profile.engine);
                };
                assert_eq!(image.size, [32, 32]);
                assert_eq!(image.hot, if text { [11, 15] } else { [16, 16] });
                let at = if text { 15 * 32 + 11 } else { 16 * 32 + 26 };
                assert_eq!(
                    image.pixels[4 * at..4 * at + 4],
                    color,
                    "{:?}",
                    t.profile.engine
                );
                assert_eq!(image.pixels[4 * (9 * 32 + 23) + 3], 0, "transparent area");
            }
            // Check the actual rendered sprite near its hotspot, including a
            // cached switch back to the previous shape. No OS mouse movement.
            let x = ((a.size.width + a.sidebar_width()) / 2. + if text { 0. } else { 10. })
                * shot.scale_factor;
            let y =
                (a.size.height + 2. * workspace::BAR - workspace::STATUS) / 2. * shot.scale_factor;
            let offset = 4 * (y as usize * shot.size.width as usize + x as usize);
            assert_eq!(
                &shot.rgba[offset..offset + 4],
                &color,
                "rendered shape {i} at {x} {y}"
            );
            for (_, _, server) in &a.test.as_ref().unwrap().pair[..2] {
                server.5.store(usize::from(i - 38), Ordering::Release);
            }
            if i == 40 {
                a.select(2);
            }
            return later(i + 1);
        }
        43 => {
            assert!(
                a.tabs
                    .iter()
                    .all(|t| matches!(t.cursor, pointer::Cursor::Default))
            );
            return later(3);
        }
        3 => {
            for j in 2..4 {
                let mut profile = a.saved[j].clone();
                let (addr, pin, _) = &a.test.as_ref().unwrap().pair[j];
                profile.server = addr.clone();
                profile.username = "lab".into();
                profile.nla = false;
                profile.engine = if j == 2 {
                    Engine::FreeRDP
                } else {
                    Engine::IronRDP
                };
                profile.last_used = j as u64 + 1;
                a.saved[j] = profile.clone();
                a.spawn(profile, Zeroizing::default(), Some(*pin));
            }
            a.select(1);
            let _ = a.work(Action::LayoutMode(Layout::Grid));
            return later(20);
        }
        20 => {
            assert!(
                a.tabs.len() == 4 && a.tabs.iter().all(Tab::live),
                "Four local RDP streams are required"
            );
            assert!(a.tiled());
            check_strip(&shot);
            let _ = a.update(Message::Work(Action::LayoutMode(Layout::Lead)));
            return later(67);
        }
        67 => {
            #[cfg(windows)]
            native_check::drag_split(a, true);
            return later(72);
        }
        72 => {
            #[cfg(windows)]
            native_check::drag_split(a, false);
            #[cfg(not(windows))]
            {
                let grid = a.desk.mosaic.grid.as_ref().unwrap();
                let split = *grid.layout().splits().next().unwrap();
                let _ = a.work(Action::Split(iced::widget::pane_grid::ResizeEvent {
                    split,
                    ratio: 0.53,
                }));
            }
            return later(68);
        }
        68 => {
            let r = a.mosaic_regions()[&a.active];
            assert!(
                r.width < a.grid_size().width * 0.57 && r.width > a.grid_size().width * 0.48,
                "Divider did not move: {r:?} cursor={:?}",
                a.placement.cursor
            );
            let focus = a.update(Message::Work(Action::Show(workspace::Dialog::SaveSpace)));
            let _ = a.update(Message::Work(Action::Name("Desarrollo".into())));
            return Task::batch([focus, later(69)]);
        }
        69 => {
            let _ = a.update(Message::Work(Action::Submit));
            assert!(a.desk.dialog.is_none(), "{:?}", a.desk.error);
            let before = a.mosaic_regions();
            a.desk.spaces = spaces::Book::load();
            assert_eq!(a.desk.spaces.items.len(), 1);
            let _ = a.update(Message::Work(Action::LayoutMode(Layout::Columns)));
            let _ = a.update(Message::Work(Action::OpenSpace(0)));
            assert_eq!(a.mosaic_regions(), before);
            assert_eq!(a.tabs.len(), 4);
            assert!(a.tabs.iter().all(Tab::live));
            return later(if cfg!(windows) { 70 } else { 76 });
        }
        #[cfg(windows)]
        70 => {
            native_check::press_tile(a, 1);
            return later(73);
        }
        #[cfg(windows)]
        73 => {
            assert_eq!(
                a.desk.mosaic.tile_drag.map(|d| d.source),
                Some(1),
                "Header press missed at {:?}, local input: {}",
                a.placement.cursor,
                a.local_input()
            );
            // Preview the hover between native press and drop without moving the
            // host cursor over the isolated window.
            let r = a.mosaic_regions()[&2];
            let position = iced::Point::new(
                a.sidebar_width() + workspace::TILE_GAP + r.center_x(),
                workspace::BAR * 2. + workspace::TILE_GAP + r.center_y(),
            );
            let _ = a.update(Message::System(
                Event::Mouse(mouse::Event::CursorMoved { position }),
                win,
            ));
            return later(74);
        }
        #[cfg(windows)]
        74 => {
            assert_eq!(a.desk.mosaic.tile_drag.and_then(|d| d.target), Some(2));
            native_check::drop_tile(a);
            return later(75);
        }
        #[cfg(windows)]
        75 => {
            let swapped = a.mosaic_regions();
            assert_eq!(swapped[&2].x, 0.);
            assert!(swapped[&1].x > 0.);
            assert_eq!(a.active, 1);
            assert!(a.desk.dialog.is_none(), "{:?}", a.desk.error);
            assert!(a.desk.mosaic.tile_drag.is_none());
            assert!(a.tabs.iter().map(|t| t.id).eq(1..=4));
            assert!(a.tabs.iter().all(Tab::live));
            a.desk.spaces = spaces::Book::load();
            let _ = a.update(Message::Work(Action::LayoutMode(Layout::Grid)));
            let _ = a.update(Message::Work(Action::OpenSpace(0)));
            assert_eq!(a.mosaic_regions(), swapped);
            assert!(a.tabs.iter().map(|t| t.id).eq(1..=4));
            assert!(a.tabs.iter().all(Tab::live));
            return later(76);
        }
        76 => {
            let open = a.update(Message::Commands(commands::Action::Open));
            return Task::batch([open, later(81)]);
        }
        81 => {
            assert!(a.desk.commands.is_some() && a.local_input());
            let _ = a.update(Message::Commands(commands::Action::Filter(
                "historial".into(),
            )));
            return Task::batch([
                a.update(Message::Commands(commands::Action::Run(None))),
                later(82),
            ]);
        }
        82 => {
            assert!(a.history.panel.is_some() && a.tiled());
            assert!(
                history::Log::load()
                    .entries
                    .iter()
                    .any(|e| e.kind == history::Kind::Connected)
            );
            let _ = a.update(Message::History(history::Action::Close));
            let _ = a.update(Message::Media(1, capture::Action::Snapshot));
            let _ = a.update(Message::Media(1, capture::Action::Toggle));
            assert!(a.tabs[0].capture.active());
            // Populate the live diagnostic with one real PCM block in a
            // memory sink, including when the selected tile is muted.
            let route = &a.tabs[0].link.audio;
            route.use_test_sink();
            route.bind();
            crate::audio::Native::default().pcm(48000, 2, &[0; 3840]);
            crate::audio::Route::default().bind();
            assert_eq!(route.signal().unwrap().codec, "PCM");
            return later(83);
        }
        83 => {
            assert!(a.panel && a.tiled());
            let _ = a.update(Message::Panel);
            use display::{Action as D, Choice};
            assert_eq!(a.active, 1);
            for action in [
                D::Open,
                D::Select(Choice::Custom),
                D::Dimension(0, "1024".into()),
                D::Dimension(1, "768".into()),
            ] {
                let _ = a.update(Message::Screen(action));
            }
            return later(77);
        }
        77 => {
            assert!(a.tiled() && a.desk.screen.is_some());
            let _ = a.update(Message::Screen(display::Action::Apply));
            return later(78);
        }
        78 => {
            use display::Action as D;
            assert_eq!(a.tabs[0].size, [1024, 768]);
            assert!(a.saved[0].resolution.is_none());
            let other = a.tabs[1].size;
            for action in [D::Freeze, D::Remember(true), D::Apply] {
                let _ = a.update(Message::Screen(action));
            }
            let disk: Vec<Profile> =
                serde_json::from_slice(&fs::read(profiles::file().unwrap()).unwrap()).unwrap();
            assert_eq!(
                disk[0].resolution,
                Some(display::Resolution::new(1024, 768, false).unwrap())
            );
            assert!(disk[1].resolution.is_none());
            assert_eq!(a.tabs[1].size, other);
            return later(79);
        }
        79 => {
            assert!(a.tiled() && a.active == 1 && a.tabs.iter().all(Tab::live));
            let _ = a.update(Message::Screen(display::Action::Close));
            let _ = a.update(Message::Media(1, capture::Action::Toggle));
            return later(84);
        }
        84 => {
            let _ = a.update(Message::Panel);
            for ext in ["png", "avi"] {
                let paths = fs::read_dir(dir.join("captures"))
                    .unwrap()
                    .flatten()
                    .filter(|file| file.path().extension().is_some_and(|v| v == ext))
                    .collect::<Vec<_>>();
                assert_eq!(paths.len(), 1);
                assert!(paths[0].metadata().unwrap().len() > 256);
            }
            let _ = a.update(Message::Work(Action::Show(workspace::Dialog::DeleteSpace(
                0,
            ))));
            let _ = a.update(Message::Work(Action::Submit));
            assert!(spaces::Book::load().items.is_empty());
            let _ = a.update(Message::Work(Action::LayoutMode(Layout::Grid)));
            return Task::batch([a.update(Message::ShowTabMenu), later(49)]);
        }
        49 => {
            assert!(a.tiled() && a.local_input() && !a.form_open);
            assert_eq!(a.desk.tab_menu.as_ref().unwrap().entries.len(), 4);
            return Task::batch([a.update(Message::OpenNew), later(32)]);
        }
        32 => {
            assert!(a.form_open && a.tiled() && a.local_input());
            let _ = a.update(Message::HideForm);
            assert!(a.tiled() && !a.local_input());
            for tab in &mut a.tabs[2..] {
                tab.mode = Mode::Adaptive;
            }
            a.select(3);
            a.focused = true;
            return Task::batch([synthetic_paste(a), later(28)]);
        }
        28 => {
            for idx in 2..4 {
                let (w, h) = a.target_for(idx, 4);
                assert_eq!(
                    a.tabs[idx].size,
                    [w as u32, h as u32],
                    "tile resize: {:?}",
                    a.tabs[idx].profile.engine
                );
            }
            assert!(
                a.test.as_ref().unwrap().pair[2].2.complete(),
                "FreeRDP paste chord"
            );
            let receivers = &a.test.as_ref().unwrap().clipboard;
            assert!(
                receivers[0].received.load(Ordering::Acquire),
                "FreeRDP paste missing"
            );
            assert!(
                !receivers[1].received.load(Ordering::Acquire),
                "Inactive tab received text"
            );
            a.select(4);
            return Task::batch([synthetic_paste(a), later(29)]);
        }
        29 => {
            assert!(
                a.test.as_ref().unwrap().pair[3].2.complete(),
                "IronRDP paste chord"
            );
            assert!(
                a.test.as_ref().unwrap().clipboard[1]
                    .received
                    .load(Ordering::Acquire),
                "IronRDP paste missing"
            );
            assert!(a.tiled() && a.active == 4);
            for guest in &a.test.as_ref().unwrap().clipboard {
                guest.announce();
            }
            return later(60);
        }
        60 => {
            let test = a.test.as_ref().unwrap();
            assert_eq!(test.copies, [paste_check::COPIED], "IronRDP remote copy");
            assert_eq!(
                test.clipboard[0].requested.load(Ordering::Acquire),
                0,
                "Inactive FreeRDP read"
            );
            assert_eq!(test.clipboard[1].requested.load(Ordering::Acquire), 1);
            a.select(3);
            a.sync_clipboard();
            for guest in &a.test.as_ref().unwrap().clipboard {
                guest.announce();
            }
            return later(61);
        }
        61 => {
            let test = a.test.as_ref().unwrap();
            assert_eq!(test.copies, [paste_check::COPIED; 2], "FreeRDP remote copy");
            assert_eq!(test.clipboard[0].requested.load(Ordering::Acquire), 1);
            assert_eq!(
                test.clipboard[1].requested.load(Ordering::Acquire),
                1,
                "Inactive IronRDP read"
            );
            let _ = a.update(Message::SessionClipboard(3, paste::Direction::ToRemote));
            a.test.as_ref().unwrap().clipboard[0].announce();
            return later(62);
        }
        62 => {
            let test = a.test.as_ref().unwrap();
            assert_eq!(test.copies.len(), 2);
            assert_eq!(
                test.clipboard[0].requested.load(Ordering::Acquire),
                1,
                "Outbound-only read"
            );
            assert_eq!(a.saved[2].clipboard, paste::Direction::Both);
            let _ = a.update(Message::Open(2));
            let _ = a.update(Message::FormClipboard(paste::Direction::Off));
            return a.update(Message::Save).chain(later(63));
        }
        63 => {
            assert!(a.form_open && !a.account_busy);
            let stored: Vec<Profile> =
                serde_json::from_slice(&fs::read(dir.join("perfiles.json")).unwrap()).unwrap();
            assert_eq!(stored[2].clipboard, paste::Direction::Off);
            assert_eq!(stored[3].clipboard, paste::Direction::Both);
            assert_eq!(a.tabs[2].profile.clipboard, paste::Direction::Off);
            assert!(a.tabs.iter().all(Tab::live));
            let _ = a.update(Message::HideForm);
            let _ = a.update(Message::SessionClipboard(3, paste::Direction::Both));
            assert_eq!(a.saved[2].clipboard, paste::Direction::Off);
            a.select(4);
            a.test.as_mut().unwrap().moved_serial = a.tabs[2].link.frame.lock().unwrap().serial;
            #[cfg(windows)]
            return native_check::press_tab(a, false);
            #[cfg(not(windows))]
            return Task::batch([a.update(Message::Transfer(3)), later(51)]);
        }
        51 => {
            let (&id, child) = a.windows.first_key_value().unwrap();
            assert_eq!(a.tabs.len(), 3);
            assert!(a.tiled() && child.detached && child.sidebar_width() == 0.);
            assert_eq!(child.window, Some(id));
            assert_eq!(child.active, 3);
            let tab = child.active().unwrap();
            assert!(tab.live());
            let (w, h) = child.target();
            assert_eq!(
                tab.size,
                [w as u32, h as u32],
                "Detached desktop should adapt"
            );
            let serial = tab.link.frame.lock().unwrap().serial;
            assert!(serial > a.test.as_ref().unwrap().moved_serial);
            a.test.as_mut().unwrap().moved_serial = serial;
            #[cfg(windows)]
            return native_check::press_tab(a, true);
            #[cfg(not(windows))]
            return Task::batch([
                a.update(Message::Child(id, Box::new(Message::Transfer(3)))),
                later(52),
            ]);
        }
        52 => {
            assert!(a.windows.is_empty() && a.tabs.len() == 4 && a.tabs.iter().all(Tab::live));
            assert_eq!(a.active, 3);
            assert_eq!(a.tabs[2].id, 3);
            let (w, h) = a.target();
            assert_eq!(
                a.tabs[2].size,
                [w as u32, h as u32],
                "Reattached desktop should adapt"
            );
            assert!(
                a.tabs[2].link.frame.lock().unwrap().serial > a.test.as_ref().unwrap().moved_serial
            );
            check_strip(&shot);
            for tab in &mut a.tabs[2..] {
                tab.mode = Mode::Fit;
            }
            // Move the other RDP engine with the toolbar action as well.
            return Task::batch([a.update(Message::Transfer(2)), later(53)]);
        }
        53 => {
            let id = *a.windows.keys().next().unwrap();
            for m in [
                Message::Settings,
                Message::SetLanguage(Language::En),
                Message::SetAppearance(Appearance::Light),
                Message::Settings,
            ] {
                let _ = a.update(Message::Child(id, Box::new(m)));
            }
            assert_eq!(a.prefs.appearance, Appearance::Light);
            assert_eq!(a.prefs.language, Language::En);
            return later(59);
        }
        59 => {
            use display::Action as D;
            let id = *a.windows.keys().next().unwrap();
            for action in [
                D::Open,
                D::Freeze,
                D::Scale(Mode::Native),
                D::Remember(true),
                D::Apply,
            ] {
                let _ = a.update(Message::Child(id, Box::new(Message::Screen(action))));
            }
            return later(80);
        }
        80 => {
            let (&id, child) = a.windows.first_key_value().unwrap();
            let t = child.active().unwrap();
            assert_eq!(t.mode, Mode::Native);
            assert!(t.live() && t.resizing.is_none());
            let disk: Vec<Profile> =
                serde_json::from_slice(&fs::read(profiles::file().unwrap()).unwrap()).unwrap();
            assert_eq!(disk[1].resolution.unwrap().mode(), Mode::Native);
            assert_eq!(
                disk[0].resolution,
                Some(display::Resolution::new(1024, 768, false).unwrap())
            );
            let _ = a.update(Message::Child(
                id,
                Box::new(Message::Screen(display::Action::Close)),
            ));
            let _ = a.update(Message::Settings);
            let _ = a.update(Message::SetLanguage(Language::Es));
            let _ = a.update(Message::SetAppearance(Appearance::Dark));
            let _ = a.update(Message::Settings);
            assert_eq!(
                a.windows.values().next().unwrap().prefs.language,
                Language::Es
            );
            let (&id, child) = a.windows.first_key_value().unwrap();
            assert!(child.active().is_some_and(|t| t.live() && t.id == 2));
            let restore = a.update(Message::System(
                Event::Window(window::Event::CloseRequested),
                id,
            ));
            assert!(a.active == 2 && a.windows.is_empty() && a.tabs.iter().all(Tab::live));
            a.select(1);
            let _ = a.work(Action::LayoutMode(Layout::Columns));
            return Task::batch([restore, later(21)]);
        }
        21 => {
            let _ = a.work(Action::LayoutMode(Layout::Rows));
            return later(22);
        }
        22 => {
            a.dismiss(4);
            a.dismiss(3);
            let _ = a.update(Message::Select(2));
            a.tabs[1].mode = Mode::Adaptive;
            return Task::batch([window::resize(win, Size::new(1248., 876.)), later(15)]);
        }
        15 => {
            assert_eq!(a.tabs[1].size, [1024, 768]);
            a.tabs[1].mode = Mode::Fit;
            a.select(1);
            a.tabs[0].mode = Mode::Adaptive;
            return later(16);
        }
        16 => {
            assert_eq!(a.tabs[0].size, [1024, 768]);
            for t in &a.tabs {
                assert!(
                    !matches!(t.cursor, pointer::Cursor::Hidden),
                    "{:?} missed DefaultPointer",
                    t.profile.engine
                );
            }
            a.tabs[0].mode = Mode::Fit;
            {
                let mut f = a.tabs[0].link.frame.lock().unwrap();
                f.meter.active = true;
                f.meter.loopback = true;
            }
            return later(18);
        }
        18 => {
            a.tabs[0].link.frame.lock().unwrap().meter.active = false;
            a.select(2);
            {
                let mut f = a.tabs[1].link.frame.lock().unwrap();
                f.meter.active = true;
                f.meter.loopback = true;
            }
            return later(19);
        }
        19 => {
            a.tabs[1].link.frame.lock().unwrap().meter.active = false;
            return Task::batch([a.update(Message::Full), later(4)]);
        }
        4 => {
            assert!(a.full && !a.prefs.reveal);
            a.select(1);
            let _ = a.update(Message::System(
                Event::Mouse(iced::mouse::Event::CursorMoved {
                    position: iced::Point::new(a.size.width / 2., 1.),
                }),
                win,
            ));
            assert!(a.tools);
            return later(39);
        }
        39 => {
            let _ = a.update(Message::System(
                Event::Mouse(iced::mouse::Event::CursorMoved {
                    position: iced::Point::new(20., 120.),
                }),
                win,
            ));
            assert!(!a.tools);
            return Task::batch([a.update(Message::Switch), later(5)]);
        }
        5 => {
            use keyboard::{
                Event, Key, Location, Modifiers,
                key::{Code, Physical},
            };
            for key in [Code::ArrowDown, Code::Enter] {
                let _ = a.key(Event::KeyPressed {
                    key: Key::Unidentified,
                    modified_key: Key::Unidentified,
                    physical_key: Physical::Code(key),
                    location: Location::Standard,
                    modifiers: Modifiers::empty(),
                    repeat: false,
                    text: None,
                });
            }
            assert_eq!(a.active, 2);
            a.select(1);
            let _ = a.update(Message::LocalKeyboard);
            assert!(a.capture && a.full);
            // Send F11 to this test window only, never to the user's foreground application.
            #[cfg(windows)]
            {
                let hwnd = shortcuts::test_hwnd();
                assert!(!hwnd.is_null());
                native_check::f11(hwnd);
                Job::none()
            }
            #[cfg(not(windows))]
            a.key(Event::KeyPressed {
                key: Key::Unidentified,
                modified_key: Key::Unidentified,
                physical_key: Physical::Code(Code::F11),
                location: Location::Standard,
                modifiers: Modifiers::empty(),
                repeat: false,
                text: None,
            })
        }
        6 => {
            assert!(!a.full && a.capture);
            let _ = a.update(Message::LocalKeyboard);
            let _ = a.update(Message::Disconnect(1));
            assert_eq!(a.confirm, Some(1));
            return later(10);
        }
        10 => {
            let _ = a.update(Message::ConfirmClose(false));
            let _ = a.update(Message::Panel);
            a.tabs[0].profile.name = "Administración remota del servidor de desarrollo".into();
            window::resize(win, Size::new(780., 540.))
        }
        11 => {
            let _ = a.update(Message::Settings);
            return later(17);
        }
        17 => {
            let _ = a.update(Message::Settings);
            if cfg!(windows) {
                return Task::batch([a.update(Message::Maximize), later(12)]);
            }
            return later(14);
        }

        12 => {
            assert!(a.maximized);
            a.update(Message::Maximize)
        }
        13 => {
            assert!(!a.maximized);
            Job::none()
        }
        _ => {
            let test = a.test.as_ref().unwrap();
            let mut report = vec![];
            for (j, t) in a.tabs.iter().enumerate() {
                let receiver = &test.pair[j].2;
                let current = t.link.frame.lock().unwrap().serial;
                let mouse = receiver.1.load(Ordering::Relaxed);
                let before = test.before[j];
                let ok = t.live()
                    && current > before
                    && mouse >= 6
                    && receiver.7.load(Ordering::Relaxed) == 3
                    && receiver.complete()
                    && !a.full;
                let meter = t.link.frame.lock().unwrap().meter.summary();
                assert!(meter["updates"].as_u64().unwrap() > 10);
                report.push(serde_json::json!({"engine":t.profile.engine,"marker_1024x768":meter,"updates_before":before,"updates_after":current,"mouse":mouse,"middle_sequence":receiver.7.load(Ordering::Relaxed),"keyboard":receiver.complete(),"ok":ok}));
            }
            fs::write(
                dir.join("report.json"),
                serde_json::to_vec_pretty(&report).unwrap(),
            )
            .unwrap();
            a.tabs.clear();
            return iced::exit();
        }
    };
    Task::batch([next, later(i + 1)])
}

#[cfg(test)]
#[test]
fn isolated_nla() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(tokio::task::LocalSet::new().run_until(async {
        for engine in [Engine::IronRDP, Engine::FreeRDP] {
            if engine == Engine::FreeRDP && !native::available() {
                continue;
            }
            for (hybrid, valid_pin) in [(true, true), (true, false), (false, true)] {
                let mut receiver = fixture::Receiver::default();
                receiver.8 = hybrid;
                let (addr, mut pin, server) = fixture::start(1, true, receiver).await.unwrap();
                if !valid_pin {
                    pin[0] ^= 1
                }
                let profile = Profile {
                    server: addr.to_string(),
                    engine,
                    username: "fixture".into(),
                    nla: true,
                    ..Default::default()
                };
                let link = session::start(
                    profile,
                    Zeroizing::new("local-only-test".into()),
                    (800, 600),
                    Some(pin),
                );
                let connected = tokio::time::timeout(Duration::from_secs(18), async {
                    loop {
                        if link.frame.lock().unwrap().serial != 0 {
                            break true;
                        }
                        if let Ok(Notice::End(e)) = link.notices.try_recv() {
                            eprintln!("{engine} hybrid={hybrid} pin={valid_pin} {e}");
                            break false;
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                })
                .await
                .unwrap();
                drop(link);
                server.abort();
                assert_eq!(
                    connected,
                    hybrid && valid_pin,
                    "{engine} hybrid={hybrid} pin={valid_pin}"
                );
            }
        }
    }));
}

// Drop a loopback transport while the guest is live. The second fixture
// deliberately has a different certificate, so it must get a fresh check.
#[cfg(test)]
#[test]
fn isolated_network_loss() {
    use tokio::net::{TcpListener, TcpStream};
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(tokio::task::LocalSet::new().run_until(async {
        for engine in [Engine::IronRDP, Engine::FreeRDP] {
            if engine == Engine::FreeRDP && !native::available() {
                continue;
            }
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let profile = Profile {
                server: listener.local_addr().unwrap().to_string(),
                engine,
                ..Default::default()
            };
            let link = session::start(profile, Zeroizing::default(), (800, 600), None);
            for round in 1..=2 {
                let (addr, pin, server) = fixture::start(round, true, Default::default())
                    .await
                    .unwrap();
                let fingerprint = pin
                    .iter()
                    .map(|b| format!("{b:02X}"))
                    .collect::<Vec<_>>()
                    .join(":");
                let (mut front, _) =
                    tokio::time::timeout(Duration::from_secs(10), listener.accept())
                        .await
                        .unwrap()
                        .unwrap();
                let mut back = TcpStream::connect(addr).await.unwrap();
                let wire = tokio::task::spawn_local(async move {
                    tokio::io::copy_bidirectional(&mut front, &mut back).await
                });
                let mut checked = false;
                tokio::time::timeout(Duration::from_secs(12), async {
                    loop {
                        if let Ok(n) = link.notices.try_recv() {
                            match n {
                                Notice::Certificate(fp, res, false) => {
                                    assert_eq!(fp, fingerprint);
                                    checked = true;
                                    res.send(true).unwrap()
                                }
                                Notice::End(e) => panic!("{engine} round {round}: {e}"),
                                _ => {}
                            }
                        }
                        if link.frame.lock().unwrap().serial != 0 {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                })
                .await
                .unwrap();
                assert!(checked);
                wire.abort();
                server.abort();
                if round == 1 {
                    tokio::time::timeout(Duration::from_secs(5), async {
                        while link.frame.lock().unwrap().retry == 0 {
                            if let Ok(Notice::End(e)) = link.notices.try_recv() {
                                panic!("{engine} did not retry: {e}")
                            }
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .unwrap();
                }
            }
        }
    }));
}

#[cfg(test)]
#[test]
fn isolated_graphics_negotiation() {
    use ironrdp_egfx::{
        pdu::{CapabilitiesAdvertisePdu, CapabilitySet},
        server::{GraphicsPipelineHandler, GraphicsPipelineServer},
    };
    use ironrdp_server::{
        GfxContext, GfxDvcBridge, GfxServerFactory, GfxServerHandle, RdpServer, ServerEvent,
        ServerEventSender,
    };
    use std::sync::{Arc, Mutex};
    struct Handler;
    impl GraphicsPipelineHandler for Handler {
        fn capabilities_advertise(&mut self, _: &CapabilitiesAdvertisePdu) {}
        fn on_ready(&mut self, _: &CapabilitySet) {}
    }
    struct Gfx(GfxServerHandle);
    impl ServerEventSender for Gfx {
        fn set_sender(&mut self, _: tokio::sync::mpsc::UnboundedSender<ServerEvent>) {}
    }
    impl GfxServerFactory for Gfx {
        fn build_gfx_handler(&self, _: GfxContext) -> Box<dyn GraphicsPipelineHandler> {
            Box::new(Handler)
        }
        fn build_server_with_handle(
            &self,
            _: GfxContext,
        ) -> Option<(GfxDvcBridge, GfxServerHandle)> {
            Some((GfxDvcBridge::new(self.0.clone()), self.0.clone()))
        }
    }
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(tokio::task::LocalSet::new().run_until(async {
        for engine in [Engine::IronRDP, Engine::FreeRDP] {
            if engine == Engine::FreeRDP && !native::available() {
                continue;
            }
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (tls, pin, _) = fixture::local_tls().unwrap();
            let handle = Arc::new(Mutex::new(GraphicsPipelineServer::new(Box::new(Handler))));
            let mut srv = RdpServer::builder()
                .with_addr(addr)
                .with_tls(tls)
                .with_input_handler(fixture::Receiver::default())
                .with_display_handler(
                    fixture::display(&Default::default(), 1, true, false).unwrap(),
                )
                .with_gfx_factory(Some(Box::new(Gfx(handle.clone()))))
                .build();
            let server = tokio::task::spawn_local(async move {
                let (socket, _) = listener.accept().await.unwrap();
                srv.run_connection(socket).await.unwrap()
            });
            let profile = Profile {
                server: addr.to_string(),
                engine,
                ..Default::default()
            };
            let link = session::start(profile, Zeroizing::default(), (800, 600), Some(pin));
            tokio::time::timeout(Duration::from_secs(8), async {
                while !handle.lock().unwrap().is_ready() {
                    if let Ok(Notice::End(e)) = link.notices.try_recv() {
                        panic!("{engine}: {e}")
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("Missing RDPGFX for {engine}"));
            let avc = handle.lock().unwrap().supports_avc420();
            eprintln!("{engine} RDPGFX AVC420={avc}");
            drop(link);
            server.abort();
        }
    }));
}

#[cfg(test)]
#[test]
fn isolated_live_download_limit() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(tokio::task::LocalSet::new().run_until(async {
        for engine in [Engine::IronRDP, Engine::FreeRDP] {
            if engine == Engine::FreeRDP && !native::available() {
                continue;
            }
            let mut receiver = fixture::Receiver::default();
            receiver.9 = true;
            let (addr, pin, server) = fixture::start(1, true, receiver).await.unwrap();
            let profile = Profile {
                server: addr.to_string(),
                engine,
                username: "fixture".into(),
                limits: limits::Limits {
                    mbps: 2,
                    ..Default::default()
                },
                ..Default::default()
            };
            let link = session::start(profile, Zeroizing::default(), (800, 600), Some(pin));
            tokio::time::timeout(Duration::from_secs(12), async {
                while link.frame.lock().unwrap().serial < 2 {
                    if let Ok(Notice::End(e)) = link.notices.try_recv() {
                        panic!("{engine}: {e}");
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .unwrap();
            let measure = async |ms| {
                let start = std::time::Instant::now();
                let (rx, tx) = link.traffic.totals();
                assert!(rx > 0 && tx > 0, "{engine} {rx} / {tx}");
                tokio::time::sleep(Duration::from_millis(ms)).await;
                (link.traffic.totals().0 - rx) as f64 * 8e-6 / start.elapsed().as_secs_f64()
            };
            let limited = measure(1800).await;
            link.traffic.configure(0);
            tokio::time::sleep(Duration::from_millis(350)).await;
            let open = measure(900).await;
            eprintln!("{engine} loopback: {limited:.2} Mbps limited / {open:.2} Mbps unlimited");
            assert!(
                (1.4..2.6).contains(&limited) && open > 3.5,
                "{engine} limited={limited}, open={open}"
            );
            drop(link);
            server.abort();
        }
    }));
}

#[cfg(test)]
#[test]
fn isolated_open_workspace_after_restart() {
    use crate::display::Resolution;
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(tokio::task::LocalSet::new().run_until(async {
        let mut before = App::empty(Preferences::default());
        before.size = Size::new(1440., 900.);
        let mut peers = vec![];
        for (i, mut engine) in [Engine::IronRDP, Engine::FreeRDP].into_iter().enumerate() {
            if engine == Engine::FreeRDP && !native::available() {
                engine = Engine::IronRDP;
            }
            let (addr, pin, server) =
                fixture::start((i + 1) as u8, true, fixture::Receiver::default())
                    .await
                    .unwrap();
            let p = Profile {
                name: format!("Lab {}", i + 1),
                server: addr.to_string(),
                username: "fixture".into(),
                engine,
                resolution: Some(Resolution::new(800, 600, i == 1).unwrap()),
                ..Default::default()
            };
            peers.push((pin, server));
            let _ = crate::routing_tests::add(&mut before, (i + 1) as u64);
            before.tabs[i].profile = p.clone();
            before.saved.push(p);
        }
        let _ = before.work(Action::LayoutMode(Layout::Lead));
        let json = serde_json::to_vec(&before.space_snapshot("Test".into()).unwrap()).unwrap();
        let mut app = App::empty(Preferences::default());
        app.size = before.size;
        app.saved = before.saved.clone();
        drop(before);
        app.desk
            .spaces
            .items
            .push(serde_json::from_slice(&json).unwrap());
        let _ = app.update(Message::Work(Action::OpenSpace(0)));
        assert!(app.tiled() && app.tabs.len() == 2 && app.active == 2);
        tokio::time::timeout(Duration::from_secs(18), async {
            loop {
                app.poll();
                for (t, (pin, _)) in app.tabs.iter_mut().zip(&peers) {
                    if let Some(cert) = t.cert.take() {
                        let expected = pin
                            .iter()
                            .map(|b| format!("{b:02X}"))
                            .collect::<Vec<_>>()
                            .join(":");
                        assert_eq!(cert.fingerprint, expected);
                        cert.reply.send(true).unwrap();
                    }
                    assert!(t.error.is_none(), "{:?}", t.error);
                }
                if app.tabs.iter().all(Tab::live) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(app.tabs[0].mode, Mode::Fit);
        assert_eq!(app.tabs[1].mode, Mode::Stretch);
        let serials: Vec<_> = app
            .tabs
            .iter()
            .map(|t| t.link.frame.lock().unwrap().serial)
            .collect();
        let now = std::time::SystemTime::now();
        app.heartbeat(now);
        app.heartbeat(now + Duration::from_secs(25));
        tokio::time::sleep(Duration::from_millis(500)).await;
        app.poll();
        for (tab, serial) in app.tabs.iter().zip(serials) {
            assert!(tab.live() && tab.link.frame.lock().unwrap().serial > serial);
        }
        app.size = Size::new(1010., 740.);
        app.resize_at = Some(std::time::Instant::now());
        app.adapt();
        for tab in &app.tabs {
            assert_eq!(tab.requested, (800, 600));
            assert_eq!(tab.size, [800, 600]);
            assert!(tab.resizing.is_none());
        }
        let _ = app.update(Message::Work(Action::OpenSpace(0)));
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.next, 3);
        drop(app);
        for (_, peer) in peers {
            peer.abort();
        }
    }));
}

#[cfg(test)]
#[test]
fn isolated_live_resolution_never_reconnects() {
    // Every fixture accepts exactly one TCP connection, then closes its listener.
    // The desktop accepts 1024x768 only. Ignored sizes must leave input and video alive.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(tokio::task::LocalSet::new().run_until(async {
        let mut sessions = Vec::new();
        for engine in [Engine::IronRDP, Engine::FreeRDP] {
            if engine == Engine::FreeRDP && !native::available() {
                continue;
            }
            for disp in [true, false] {
                let (addr, pin, server) =
                    fixture::start(1, disp, Default::default()).await.unwrap();
                let profile = Profile {
                    engine,
                    server: addr.to_string(),
                    username: "fixture".into(),
                    ..Default::default()
                };
                let link = session::start_configured(
                    profile,
                    Some(Zeroizing::default()),
                    (800, 600),
                    Some(pin),
                    &Preferences {
                        disable_reconnect: true,
                        ..Default::default()
                    },
                );
                sessions.push((engine, disp, link, server));
            }
        }
        for expected in [[800, 600], [1024, 768]] {
            tokio::time::timeout(Duration::from_secs(12), async {
                loop {
                    let mut ready = true;
                    for (engine, disp, link, server) in &sessions {
                        assert!(!server.is_finished(), "{engine} disp={disp}");
                        let size = link.frame.lock().unwrap().size;
                        ready &= size == if *disp { expected } else { [800, 600] };
                    }
                    if ready {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            })
            .await
            .unwrap();
            for (_, _, link, _) in &sessions {
                link.send(if expected == [800, 600] {
                    Input::Resize(1024, 768)
                } else {
                    Input::Resize(1600, 900)
                });
            }
        }
        // Wait beyond IronRDP's capability and reactivation deadlines.
        tokio::time::sleep(Duration::from_secs(9)).await;
        let serials: Vec<_> = sessions
            .iter()
            .map(|(_, _, link, _)| link.frame.lock().unwrap().serial)
            .collect();
        tokio::time::sleep(Duration::from_millis(380)).await;
        for ((engine, disp, link, server), serial) in sessions.into_iter().zip(serials) {
            let mut fallback = false;
            while let Ok(notice) = link.notices.try_recv() {
                match notice {
                    Notice::End(e) => panic!("{engine} disp={disp}: {e}"),
                    Notice::Certificate(..) => panic!("unexpected certificate prompt"),
                    Notice::Fallback => fallback = true,
                }
            }
            assert!(!server.is_finished(), "{engine} disp={disp}");
            if engine == Engine::IronRDP {
                assert!(fallback, "disp={disp}");
            }
            {
                let frame = link.frame.lock().unwrap();
                assert_eq!(frame.size, if disp { [1024, 768] } else { [800, 600] });
                assert!(
                    frame.serial > serial,
                    "{engine} disp={disp} stopped rendering"
                );
            }
            drop(link);
            server.abort();
        }
    }));
}
