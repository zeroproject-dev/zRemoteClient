//! Local, bounded event log. Never persist a server response, command line or account.
use crate::{App, Engine, Job, Tab, Task, profiles, tr};
use iced::widget::operation;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    time::{Duration, Instant},
};

const MAX: usize = 200;

#[derive(Clone)]
pub enum Action {
    Open,
    Close,
    Filter(String),
    Clear,
    Confirm(bool),
    Toggle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Connecting,
    Connected,
    Retrying,
    Restored,
    Closed,
    Certificate,
    Network,
    Credentials,
    Adapter,
    Interrupted,
    Failed,
}

impl Kind {
    pub fn failed(self) -> bool {
        matches!(
            self,
            Self::Network | Self::Credentials | Self::Adapter | Self::Interrupted | Self::Failed
        )
    }
    pub fn label(self) -> &'static str {
        use Kind::*;
        tr(match self {
            Connecting => "Conectando…",
            Connected => "Sesión iniciada",
            Retrying => "Reconectando…",
            Restored => "Conexión recuperada",
            Closed => "Sesión cerrada",
            Certificate => "Verificar certificado",
            Network => "Conexión de red perdida",
            Credentials => "Revisar credenciales",
            Adapter => "Motor no disponible",
            Interrupted => "Sesión interrumpida",
            Failed => "No se pudo conectar",
        })
    }
    pub fn hint(self) -> &'static str {
        use Kind::*;
        tr(match self {
            Network | Retrying => "Comprueba la red y el acceso al puerto RDP.",
            Certificate => "Comprueba la huella del certificado con el administrador.",
            Credentials => "Revisa el usuario, el dominio y la contraseña guardada.",
            Adapter => "Comprueba el adaptador de FreeRDP o prueba IronRDP.",
            Failed => "Comprueba el destino, las credenciales y el modo NLA.",
            Interrupted => "Revisa el estado del servidor y vuelve a conectar.",
            _ => "",
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub engine: Engine,
    pub kind: Kind,
    pub at: i64,
    pub size: [u32; 2],
    pub code: Option<u32>,
}
impl Entry {
    pub fn stamp(&self) -> String {
        let Ok(time) = time::OffsetDateTime::from_unix_timestamp(self.at) else {
            return "—".into();
        };
        format!(
            "{:02}/{:02} {:02}:{:02}:{:02}",
            time.day(),
            time.month() as u8,
            time.hour(),
            time.minute(),
            time.second()
        )
    }
    fn observe(t: &Tab, previous: Option<Kind>) -> Self {
        use Kind::*;
        let mut code = None;
        let kind = if let Some(e) = &t.error {
            code = e
                .strip_prefix("FreeRDP no pudo conectar (0x")
                .and_then(|s| s.split_once(')'))
                .and_then(|(s, _)| u32::from_str_radix(s, 16).ok());
            if e.contains("certificado") {
                Certificate
            } else if e.contains("contraseña") || e.contains("credencial guardada") {
                Credentials
            } else if e.contains("red.") || e.contains("timed out") {
                Network
            } else if e.contains("adaptador") || e.contains("bibliotecas") {
                Adapter
            } else if e.contains("cerró la conexión") || e.contains("interrump") {
                Interrupted
            } else {
                Failed
            }
        } else if t.cert.is_some() {
            Certificate
        } else if t.live() {
            if matches!(previous, Some(Retrying | Restored)) {
                Restored
            } else {
                Connected
            }
        } else if t.link.frame.try_lock().is_ok_and(|f| f.retry > 0) {
            Retrying
        } else {
            Connecting
        };
        Self {
            name: t.profile.name.clone(),
            engine: t.profile.engine,
            kind,
            at: time::OffsetDateTime::now_utc().unix_timestamp(),
            size: t.size,
            code,
        }
    }
}

#[derive(Default)]
pub struct View {
    pub query: String,
    pub confirm: bool,
}
#[derive(Default)]
pub struct Log {
    pub entries: Vec<Entry>,
    pub panel: Option<View>,
    pub error: bool,
    seen: BTreeMap<u64, Entry>,
    checked: Option<Instant>,
    unreadable: bool,
}
fn path() -> Option<PathBuf> {
    profiles::file().map(|p| p.with_file_name("historial.json"))
}
impl Log {
    pub fn load() -> Self {
        let Some(path) = path().filter(|p| p.exists()) else {
            return Self::default();
        };
        match std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<Entry>>(&bytes).ok())
        {
            Some(mut entries) => {
                entries.truncate(MAX);
                Self {
                    entries,
                    ..Self::default()
                }
            }
            None => Self {
                unreadable: true,
                error: true,
                ..Self::default()
            },
        }
    }
    fn save(&mut self) {
        self.entries.truncate(MAX);
        self.error = self.unreadable
            || path().is_some_and(|p| profiles::write_json(&p, &self.entries).is_err());
    }
}
impl App {
    pub fn sync_history(&mut self, force: bool) {
        if self.detached
            || self.prefs.no_history
            || self.history.unreadable
            || (!force
                && self
                    .history
                    .checked
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(400)))
        {
            return;
        }
        self.history.checked = Some(Instant::now());
        let mut previous = std::mem::take(&mut self.history.seen);
        let mut changed = false;
        for tab in self
            .tabs
            .iter()
            .chain(self.windows.values().flat_map(|w| w.tabs.iter()))
        {
            let last = previous.remove(&tab.id).map(|o| o.kind);
            let now = Entry::observe(tab, last);
            if last != Some(now.kind) {
                self.history.entries.insert(0, now.clone());
                changed = true;
            }
            self.history.seen.insert(tab.id, now);
        }
        for (_, mut item) in previous {
            item.kind = Kind::Closed;
            item.at = time::OffsetDateTime::now_utc().unix_timestamp();
            item.code = None;
            self.history.entries.insert(0, item);
            changed = true;
        }
        if changed {
            self.history.save();
        }
    }

    pub fn history_action(&mut self, action: Action) -> Job {
        use Action::*;
        match action {
            Open => {
                self.release();
                self.leave_editor();
                self.sync_history(true);
                self.history.panel = Some(View::default());
                return operation::focus("history-query");
            }
            Close => self.history.panel = None,
            Toggle => {
                self.prefs.no_history = !self.prefs.no_history;
                self.prefs_error = self.prefs.save().is_err();
                self.history.seen.clear();
            }
            _ => {
                if let Some(panel) = &mut self.history.panel {
                    match action {
                        Filter(value) => panel.query = value,
                        Clear => panel.confirm = true,
                        Confirm(yes) => {
                            let clear = yes && panel.confirm;
                            panel.confirm = false;
                            if clear {
                                self.history.entries.clear();
                                self.history.unreadable = false;
                                self.history.save();
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        Task::none()
    }
}
