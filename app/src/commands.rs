//! Search the commands available in the current window, alongside tabs and profiles.
use crate::{
    App, Job, Message, Task,
    bindings::Command as Cmd,
    display, tr,
    workspace::{Action as Work, Dialog},
};
use iced::widget::{operation, scrollable::RelativeOffset};

#[derive(Clone)]
pub enum Action {
    Open,
    Close,
    Filter(String),
    Move(bool),
    Run(Option<usize>),
}

pub struct Item {
    pub icon: &'static str,
    pub label: String,
    pub detail: String,
    action: Message,
}

#[derive(Default)]
pub struct Menu {
    pub query: String,
    pub items: Vec<Item>,
    pub selected: usize,
}

fn fold(value: &str) -> String {
    value
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' | 'ü' => 'u',
            _ => c,
        })
        .collect()
}

impl App {
    fn search_commands(&self, query: String) -> Menu {
        let terms = fold(&query);
        let mut items = vec![];
        let mut add = |icon, label: &str, detail: String, action: Message| {
            let text = fold(&format!("{label} {detail}"));
            if terms.split_whitespace().all(|part| text.contains(part)) {
                items.push(Item {
                    icon,
                    label: label.into(),
                    detail,
                    action,
                });
            }
        };
        let hint = |key| self.prefs.bindings.label(key);
        if let Some(tab) = self.active().filter(|t| t.live()) {
            add(
                "monitor",
                tr("Pantalla y resolución"),
                String::new(),
                Message::Screen(display::Action::Open),
            );
            add("expand", Cmd::Full.label(), hint(Cmd::Full), Message::Full);
            add(
                "keyboard",
                Cmd::Capture.label(),
                hint(Cmd::Capture),
                Message::LocalKeyboard,
            );
            add(
                "more",
                tr("Controles de sesión"),
                String::new(),
                Message::Panel,
            );
            add(
                "camera",
                tr("Capturar pantalla"),
                "PNG".into(),
                Message::Media(tab.id, crate::capture::Action::Snapshot),
            );
            add(
                "record",
                tab.capture.label(),
                tr("AVI · Sin audio").into(),
                Message::Media(tab.id, crate::capture::Action::Toggle),
            );
            add(
                "folder",
                tr("Abrir carpeta de capturas"),
                String::new(),
                Message::Media(tab.id, crate::capture::Action::Folder),
            );
            add(
                if self.detached { "attach" } else { "detach" },
                tr(if self.detached {
                    "Reintegrar en la ventana principal"
                } else {
                    "Separar en otra ventana"
                }),
                String::new(),
                Message::Transfer(self.active),
            );
        }
        if !self.detached {
            add(
                "clock",
                tr("Historial y diagnóstico"),
                String::new(),
                Message::History(crate::history::Action::Open),
            );
            add(
                "plus",
                tr("Nueva conexión RDP"),
                String::new(),
                Message::OpenNew,
            );
            add(
                "search",
                Cmd::Search.label(),
                hint(Cmd::Search),
                Message::Search,
            );
            if self.tabs.len() > 1 {
                add(
                    "grid",
                    tr("Mosaico"),
                    String::new(),
                    Message::Work(Work::ResumeMosaic),
                );
                add(
                    "save-space",
                    tr("Guardar espacio de trabajo"),
                    String::new(),
                    Message::Work(Work::Show(Dialog::SaveSpace)),
                );
            }
            for t in self.all_tabs() {
                add(
                    "monitor",
                    &t.profile.name,
                    tr("Ir a la sesión").to_owned(),
                    Message::Select(t.id),
                );
            }
            for (i, s) in self.desk.spaces.items.iter().enumerate() {
                add(
                    "layers",
                    &s.name,
                    tr("Abrir espacio").to_owned(),
                    Message::Work(Work::OpenSpace(i)),
                );
            }
            add(
                "swap",
                tr("Importar / Exportar"),
                String::new(),
                Message::Work(Work::Show(Dialog::Import)),
            );
        }
        add(
            "gear",
            Cmd::Settings.label(),
            hint(Cmd::Settings),
            Message::Settings,
        );
        if !self.detached {
            add(
                "refresh",
                tr("Actualizaciones"),
                format!("v{}", crate::updates::VERSION),
                Message::Updates(crate::updates::Action::Open),
            );
            for (i, p) in self.saved.iter().enumerate() {
                if self.matching_tab(p).is_some_and(crate::Tab::live) {
                    continue;
                }
                add(
                    "monitor",
                    &p.name,
                    format!("{} · {}", tr("Abrir conexión"), p.server),
                    Message::Work(Work::Browse(i)),
                );
            }
        }
        Menu {
            query,
            items,
            selected: 0,
        }
    }

    pub fn commands(&mut self, action: Action) -> Job {
        use Action::*;
        match action {
            Open => {
                self.release();
                self.leave_editor();
                self.desk.commands = Some(self.search_commands(String::new()));
                return operation::focus("commands-query");
            }
            Close => self.desk.commands = None,
            Filter(text) if self.desk.commands.is_some() => {
                self.desk.commands = Some(self.search_commands(text));
                return operation::snap_to("commands-results", RelativeOffset::START);
            }
            Move(back) => {
                if let Some(menu) = &mut self.desk.commands {
                    let n = menu.items.len().max(1);
                    menu.selected = (menu.selected + if back { n - 1 } else { 1 }) % n;
                    let y = menu.selected as f32 / n.saturating_sub(1).max(1) as f32;
                    return operation::snap_to("commands-results", RelativeOffset { x: 0., y });
                }
            }
            Run(index) => {
                if let Some(menu) = &self.desk.commands
                    && let Some(item) = menu.items.get(index.unwrap_or(menu.selected))
                {
                    let message = item.action.clone();
                    self.desk.commands = None;
                    return Task::done(message);
                }
            }
            _ => {}
        }
        Task::none()
    }
}
