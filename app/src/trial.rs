//! Opt-in, operator-assisted RDP check. Does not write screenshots, keystrokes or secrets.
use super::*;
use keyboard::key::Code;
use serde_json::json;
use std::{fs::OpenOptions, io::Write, time::Instant};
pub struct Endpoint(Profile, Zeroizing<String>, [u8; 32]);
pub struct Run {
    peers: Vec<Endpoint>,
    pass: usize,
    phase: u8,
    at: Instant,
    start: Instant,
    first: [Option<u128>; 2],
    row: usize,
    flags: u8,
    sent: bool,
    marker: bool,
    result: std::path::PathBuf,
}
#[derive(Default)]
pub struct Meter {
    pub active: bool,
    pub loopback: bool,
    last: Option<i16>,
    pub changes: Vec<Instant>,
}
// Detect the specific host's three-colour signature at the centre of the
// test window. No typing is permitted without its white focus indicator.
pub fn marker(size: [u32; 2], pixels: &[u8], host: u64) -> Option<(bool, u8, i16)> {
    let [w, h] = size;
    if w < 480 || h < 280 {
        return None;
    }
    let x = (w - 480) / 2;
    let y = (h - 280) / 2 + 20;
    let rgb = |dx| {
        let i = ((w * y + x + dx) as usize) * 4;
        [pixels[i + 2], pixels[i + 1], pixels[i]]
    };
    if !matches!(rgb(20), [190..=255, 0..=90, 0..=90])
        || !matches!(rgb(60), [0..=90, 180..=255, 0..=90])
    {
        return None;
    }
    if if host % 2 == 1 {
        !matches!(rgb(100), [0..=90, 0..=90, 180..=255])
    } else {
        !matches!(rgb(100), [180..=255, 180..=255, 0..=100])
    } {
        return None;
    }
    let mut flags = 0;
    for k in 0..7 {
        if rgb(236 + k * 36)[1] > 140 {
            flags |= 1 << k
        }
    }
    Some((rgb(140)[1] > 195, flags, i16::from(rgb(184)[1])))
}
impl Meter {
    pub fn summary(&self) -> serde_json::Value {
        let mut gaps = self
            .changes
            .windows(2)
            .map(|p| (p[1] - p[0]).as_secs_f64() * 1000.)
            .collect::<Vec<_>>();
        let span = gaps.iter().sum::<f64>();
        gaps.sort_by(f64::total_cmp);
        json!({"updates":self.changes.len(),"span_ms":span.round(),"changes_per_second":(10000.*gaps.len() as f64/span.max(1.)).round()/10.,"p95_ms":gaps.get(gaps.len()*95/100).map(|v|v.round())})
    }
    pub fn sample(&mut self, value: i16) {
        if self.last.is_none_or(|old| (old - value).abs() >= 17) {
            self.changes.push(Instant::now());
            self.last = Some(value)
        }
    }
}
pub fn boot(mut a: App) -> (App, Job) {
    let mut peers = vec![];
    let result = std::env::var_os("ZRC_REPORT").expect("report");
    for name in ["Archsway", "Voidlinux"] {
        if std::env::var_os(format!("ZRC_PIN_{name}")).is_none() {
            continue;
        }
        let Some(p) = a
            .saved
            .iter()
            .find(|t| {
                t.name.eq_ignore_ascii_case(name)
                    && std::env::var(format!("ZRC_ADDR_{name}")).is_ok_and(|v| v == t.server)
            })
            .cloned()
        else {
            eprintln!("Perfil ausente o modificado. Prueba cancelada.");
            return (a, iced::exit());
        };
        let sha = std::env::var(format!("ZRC_PIN_{name}")).unwrap();
        assert!(sha.len() == 64 && sha.bytes().all(|c| c.is_ascii_hexdigit()));
        let hash = std::array::from_fn(|i| u8::from_str_radix(&sha[2 * i..2 * i + 2], 16).unwrap());
        let pass = Zeroizing::new(
            rpassword::prompt_password(format!("{name} - contraseña RDP (Enter para omitir): "))
                .unwrap(),
        );
        peers.push(Endpoint(p, pass, hash))
    }
    if peers.iter().all(|e| e.1.is_empty()) {
        return (a, iced::exit());
    }
    a.prefs.mode = Mode::Adaptive;
    a.prefs.reveal = false;
    a.trial = Some(Run {
        peers,
        pass: 0,
        phase: 0,
        at: Instant::now(),
        start: Instant::now(),
        first: [None; 2],
        row: 0,
        flags: 0,
        sent: false,
        marker: false,
        result: result.into(),
    });
    (a, later(600))
}
fn later(ms: u64) -> Job {
    Task::perform(tokio::time::sleep(Duration::from_millis(ms)), |_| {
        Message::Trial
    })
}
fn key(a: &mut App, code: Code, down: bool, modifiers: keyboard::Modifiers) -> Job {
    use keyboard::{Event, Key, Location, key::Physical};
    let physical_key = Physical::Code(code);
    let location = Location::Standard;
    let key = Key::Unidentified;
    let modified_key = Key::Unidentified;
    a.key(if down {
        Event::KeyPressed {
            key,
            modified_key,
            physical_key,
            location,
            modifiers,
            text: None,
            repeat: false,
        }
    } else {
        Event::KeyReleased {
            key,
            modified_key,
            physical_key,
            location,
            modifiers,
        }
    })
}
fn gesture(a: &mut App) {
    let t = a.active().unwrap();
    let (id, x, y) = (t.id, (t.size[0] / 2) as u16, (t.size[1] / 2) as u16);
    let _ = a.update(Message::Pointer(id, Input::Mouse(0x800, x - 16, y - 16)));
    for m in [0x800, 0x9000, 0x1000, 0x278] {
        let _ = a.update(Message::Pointer(id, Input::Mouse(m, x, y)));
    }
    use Code::*;
    for pair in [
        &[AltRight, KeyN][..],
        &[ShiftLeft, AltRight, KeyN],
        &[ControlLeft, KeyN],
    ] {
        for &k in pair {
            let _ = key(a, k, true, keyboard::Modifiers::empty());
        }
        for &k in pair.iter().rev() {
            let _ = key(a, k, false, keyboard::Modifiers::empty());
        }
    }
}
impl Run {
    fn log(&self, v: serde_json::Value) {
        let mut f = OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.result)
            .unwrap();
        writeln!(f, "{v}").unwrap();
        eprintln!("{v}");
    }
    fn step(&mut self, a: &mut App) -> Job {
        let Some(win) = a.window else {
            return later(150);
        };
        let elapsed = self.at.elapsed().as_millis();
        match self.phase {
            0 => {
                self.phase = 1;
                return Task::batch([window::resize(win, Size::new(1280., 820.)), later(550)]);
            }
            1 => {
                self.first = [None; 2];
                self.start = Instant::now();
                for Endpoint(p, password, pin) in &self.peers {
                    let idx = usize::from(p.name.eq_ignore_ascii_case("voidlinux"));
                    a.next = (self.pass * 2 + idx + 1) as u64;
                    if password.is_empty() {
                        continue;
                    }
                    let mut p = p.clone();
                    p.nla = false;
                    p.engine = if (idx + self.pass).is_multiple_of(2) {
                        Engine::FreeRDP
                    } else {
                        Engine::IronRDP
                    };
                    a.spawn(p, password.clone(), Some(*pin));
                }
                self.row = 0;
                a.select(a.tabs[0].id);
                self.phase = 2;
            }
            2 => {
                for (i, t) in a.tabs.iter().enumerate() {
                    if t.live() {
                        self.first[i].get_or_insert(self.start.elapsed().as_millis());
                    }
                }
                if elapsed < 11000 && a.tabs.iter().any(|t| !t.live() && t.error.is_none()) {
                    return later(50);
                }
                self.phase = 3;
            }
            3 => {
                self.sent = false;
                self.marker = false;
                self.flags = 0;
                if let Some(t) = a.active() {
                    self.log(json!({"host":t.profile.name,"engine":t.profile.engine,"first_ms":self.first[self.row],"size":t.size,"live":t.live(),"hidden":matches!(t.cursor, pointer::Cursor::Hidden),"error":t.error.is_some(),"keyboard_layout":crate::keys::layout()}));
                }
                self.phase = 4;
            }
            4 => {
                let t = a.active().unwrap();
                let check = t.link.frame.lock().unwrap().signature(t.id);
                if check.is_none() && t.live() && elapsed < 6000 {
                    return later(100);
                }
                if let Some((focused, _, _)) = check {
                    self.marker = true;
                    if focused && a.focused {
                        gesture(a);
                        self.sent = true;
                    }
                }
                let mut f = a.active().unwrap().link.frame.lock().unwrap();
                f.meter = Meter {
                    active: true,
                    ..Default::default()
                };
                self.phase = 5;
            }
            5 => {
                if elapsed < 5000 {
                    return later(100);
                }
                let t = a.active().unwrap();
                let mut f = t.link.frame.lock().unwrap();
                f.meter.active = false;
                if let Some((_, flags, _)) = f.signature(t.id) {
                    self.flags = flags
                }
                let n = f.meter.changes.len();
                let mut intervals = f
                    .meter
                    .changes
                    .windows(2)
                    .map(|p| (p[1] - p[0]).as_millis())
                    .collect::<Vec<_>>();
                intervals.sort();
                self.log(json!({"host":t.profile.name,"engine":t.profile.engine,"marker":self.marker,"sent":self.sent,"visible_updates":n,"sample_ms":elapsed,"p95_ms":intervals.get(intervals.len()*95/100),"input_bits":self.flags,"size":t.size,"hidden":matches!(t.cursor, pointer::Cursor::Hidden)}));
                drop(f);
                self.phase = 6;
                self.at = Instant::now();
                return Task::batch([
                    key(a, Code::F11, true, keyboard::Modifiers::empty()),
                    later(250),
                ]);
            }
            6 | 7 => {
                let t = a.active().unwrap();
                let target = a.target();
                let ok = (t.size[0], t.size[1]) == (target.0 as u32, target.1 as u32);
                if t.live() && elapsed < 5000 && (!ok || elapsed < 1300) {
                    return later(100);
                }
                self.log(json!({"host":t.profile.name,"engine":t.profile.engine,"error":t.error.is_some(),"fullscreen":a.full,"target":target,"size":t.size,"ok":ok&&t.live(),"ms":elapsed,"fallback":t.fallback,"pattern":t.link.frame.lock().unwrap().signature(t.id).is_some()}));
                if self.phase == 6 {
                    self.phase = 7;
                    self.at = Instant::now();
                    return Task::batch([
                        key(a, Code::F11, true, keyboard::Modifiers::empty()),
                        later(250),
                    ]);
                }
                if self.row + 1 < a.tabs.len() {
                    self.row += 1;
                    let _ = key(a, Code::Tab, true, keyboard::Modifiers::CTRL);
                    self.log(json!({"ctrl_tab":a.active==a.tabs[self.row].id}));
                    self.phase = 3;
                } else {
                    a.release();
                    a.tabs.clear();
                    a.select(HOME);
                    self.phase = 8;
                }
            }
            _ => {
                if self.pass == 1 {
                    self.log(json!({"done":true}));
                    return iced::exit();
                }
                if elapsed < 3300 {
                    return later(200);
                }
                self.pass += 1;
                self.phase = 1;
            }
        }
        self.at = Instant::now();
        later(150)
    }
}
pub fn tick(a: &mut App) -> Job {
    let Some(mut run) = a.trial.take() else {
        return Job::none();
    };
    let job = run.step(a);
    a.trial = Some(run);
    job
}
