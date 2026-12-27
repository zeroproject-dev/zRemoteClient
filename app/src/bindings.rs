use crate::{App, keys, tr};
use iced::keyboard::Modifiers;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Full,
    Capture,
    Next,
    Previous,
    Open,
    Settings,
    Switch,
    Search,
    Palette,
}
use Command::*;
pub const COMMANDS: [Command; 9] = [
    Full, Capture, Next, Previous, Open, Settings, Switch, Search, Palette,
];

impl Command {
    pub fn label(self) -> &'static str {
        tr(match self {
            Full => "Pantalla completa",
            Capture => "Capturar o liberar teclado",
            Next => "Pestaña siguiente",
            Previous => "Pestaña anterior",
            Open => "Abrir conexión",
            Settings => "Configuración",
            Switch => "Sesiones",
            Search => "Buscar conexiones",
            Palette => "Paleta de comandos",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Chord(u16, u8);
impl Chord {
    fn from(scan: u16, m: Modifiers) -> Self {
        Self(
            scan,
            u8::from(m.control())
                | (u8::from(m.alt()) << 1)
                | (u8::from(m.shift()) << 2)
                | (u8::from(m.logo()) << 3),
        )
    }
    fn label(self) -> String {
        let mut parts = vec![];
        for (i, label) in ["Ctrl", "Alt", "Shift", "Super"].into_iter().enumerate() {
            if self.1 & (1 << i) != 0 {
                parts.push(label)
            }
        }
        parts.push(keys::name(self.0));
        parts.join(" + ")
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Bindings {
    #[serde(deserialize_with = "read_shortcuts")]
    shortcuts: [Chord; 9],
    pub remap: BTreeMap<u16, u16>,
}
fn read_shortcuts<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[Chord; 9], D::Error> {
    let mut keys = Vec::<Chord>::deserialize(d)?;
    if keys.len() == 8 {
        // Keep prior user bindings, even if one already owns Ctrl+Shift+P.
        if let Some(free) = [25, 37, 24, 33, 35, 50, 17, 20, 57]
            .map(|k| Chord(k, 5))
            .into_iter()
            .find(|c| !keys.contains(c))
        {
            keys.push(free);
        }
    }
    keys.try_into()
        .map_err(|_| serde::de::Error::custom("invalid shortcut count"))
}
impl Default for Bindings {
    fn default() -> Self {
        Self {
            shortcuts: [
                Chord(87, 0),
                Chord(88, 7),
                Chord(15, 1),
                Chord(15, 5),
                Chord(20, 3),
                Chord(25, 3),
                Chord(57, 3),
                Chord(37, 3),
                Chord(25, 5),
            ],
            remap: BTreeMap::new(),
        }
    }
}
impl Bindings {
    pub fn label(&self, cmd: Command) -> String {
        self.shortcuts[cmd as usize].label()
    }
    pub fn hint(&self, cmd: Command, title: &str) -> String {
        format!("{} · {}", tr(title), self.label(cmd))
    }
    pub fn lookup(&self, scan: Option<u16>, m: Modifiers) -> Option<Command> {
        let chord = Chord::from(scan?, m);
        COMMANDS
            .into_iter()
            .find(|c| self.shortcuts[*c as usize] == chord)
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    #[default]
    Closed,
    List,
    Listen(Command),
    Source,
    Destination(u16),
    Remove(u16),
    Reset,
    Conflict,
}
impl App {
    pub fn edit_binding(&mut self, edit: Edit) {
        match edit {
            Edit::Reset => self.prefs.bindings = Bindings::default(),
            Edit::Remove(scan) => {
                self.prefs.bindings.remap.remove(&scan);
            }
            state => {
                self.binding_editor = state;
                return;
            }
        }
        self.binding_editor = Edit::List;
        self.prefs_error = self.prefs.save().is_err();
    }
    pub fn record_binding(&mut self, scan: u16, mods: Modifiers) {
        use Edit::*;
        let bindings = &mut self.prefs.bindings;
        if scan == 1 {
            self.binding_editor = if self.binding_editor == List {
                Closed
            } else {
                List
            };
            return;
        }
        match self.binding_editor {
            Listen(cmd) => {
                if matches!(scan, 29 | 42 | 54 | 56 | 0x11d | 0x138 | 0x15b | 0x15c) {
                    return;
                }
                // Preserve the emergency fullscreen exit and avoid swallowing normal typing.
                if (mods.control() && mods.alt() && matches!(scan, 28 | 0x11c))
                    || (!mods.control()
                        && !mods.alt()
                        && !mods.logo()
                        && !matches!(scan, 59..=68 | 87 | 88))
                    || bindings
                        .lookup(Some(scan), mods)
                        .is_some_and(|other| other != cmd)
                {
                    self.binding_editor = Conflict;
                    return;
                }
                bindings.shortcuts[cmd as usize] = Chord::from(scan, mods);
            }
            Source => {
                self.binding_editor = Destination(scan);
                return;
            }
            Destination(from) => {
                if from == scan {
                    bindings.remap.remove(&from);
                } else {
                    bindings.remap.insert(from, scan);
                }
            }
            _ => return,
        }
        self.binding_editor = List;
        self.prefs_error = self.prefs.save().is_err();
    }
}
