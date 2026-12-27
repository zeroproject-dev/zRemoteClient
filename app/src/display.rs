mod live;
use crate::{App, Engine, Input, Tab, profiles};
pub use live::{Action, Editor};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Adaptive,
    Fit,
    Native,
    Stretch,
}
impl Mode {
    pub const ALL: [Self; 4] = [Self::Adaptive, Self::Fit, Self::Native, Self::Stretch];
    pub fn label(self) -> &'static str {
        match self {
            Self::Adaptive => crate::tr("Adaptativa"),
            Self::Fit => crate::tr("Autoajuste"),
            Self::Native => crate::tr("Servidor 1:1"),
            Self::Stretch => crate::tr("Estirar"),
        }
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub updates: crate::updates::Preferences,
    pub bindings: crate::bindings::Bindings,
    pub language: crate::Language,
    pub appearance: crate::Appearance,
    pub reveal: bool,
    pub allow_cursor_hide: bool,
    pub auto_check: bool,
    pub disable_reconnect: bool,
    pub restore_windows: bool,
    pub no_history: bool,
    pub classic_graphics: bool,
    pub mode: Mode,
    pub hide_sidebar: bool,
    pub folders: Vec<String>,
}
impl Preferences {
    pub fn load() -> Self {
        profiles::file()
            .and_then(|p| std::fs::read(p.with_file_name("interfaz.json")).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) -> anyhow::Result<()> {
        let file = profiles::file()
            .ok_or_else(|| anyhow::anyhow!(crate::tr("Sin carpeta de configuración")))?
            .with_file_name("interfaz.json");
        profiles::write_json(&file, self)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawResolution")]
pub struct Resolution {
    pub width: u16,
    pub height: u16,
    pub stretch: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    native: bool,
}
#[derive(Deserialize)]
struct RawResolution {
    width: u16,
    height: u16,
    #[serde(default)]
    stretch: bool,
    #[serde(default)]
    native: bool,
}
impl TryFrom<RawResolution> for Resolution {
    type Error = &'static str;
    fn try_from(v: RawResolution) -> Result<Self, Self::Error> {
        let mut result = Self::new(v.width, v.height, v.stretch)?;
        result.native = v.native && !v.stretch;
        Ok(result)
    }
}
impl Resolution {
    pub const INVALID: &'static str = "Usa un ancho de 200 a 8192 y un alto de 200 a 4096 píxeles.";
    pub fn new(width: u16, height: u16, stretch: bool) -> Result<Self, &'static str> {
        if !(200..=8192).contains(&width) || !(200..=4096).contains(&height) {
            return Err(Self::INVALID);
        }
        Ok(Self {
            width,
            height,
            stretch,
            native: false,
        })
    }
    pub fn scaled(mut self, mode: Mode) -> Self {
        self.stretch = mode == Mode::Stretch;
        self.native = mode == Mode::Native;
        self
    }
    pub fn mode(self) -> Mode {
        if self.native {
            Mode::Native
        } else if self.stretch {
            Mode::Stretch
        } else {
            Mode::Fit
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Default,
    Adaptive,
    Fixed(u16, u16),
    Custom,
}
impl Choice {
    pub const PRESETS: [Self; 9] = [
        Self::Default,
        Self::Fixed(1024, 768),
        Self::Fixed(1280, 720),
        Self::Fixed(1366, 768),
        Self::Fixed(1600, 900),
        Self::Fixed(1920, 1080),
        Self::Fixed(2560, 1440),
        Self::Fixed(3840, 2160),
        Self::Custom,
    ];
}
impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Default => f.write_str(crate::tr("Según la ventana")),
            Self::Adaptive => f.write_str(Mode::Adaptive.label()),
            Self::Fixed(w, h) => write!(f, "{w} × {h}"),
            Self::Custom => f.write_str(crate::tr("Personalizada")),
        }
    }
}
impl App {
    pub fn choose_size(&mut self, choice: Choice) {
        let previous = self.form.resolution.unwrap_or(Resolution {
            width: 1920,
            height: 1080,
            stretch: false,
            native: false,
        });
        self.desk.custom_size = None;
        self.form.force_adaptive = choice == Choice::Adaptive;
        self.form.resolution = match choice {
            Choice::Adaptive | Choice::Default => None,
            Choice::Fixed(width, height) => Some(Resolution {
                width,
                height,
                ..previous
            }),
            Choice::Custom => {
                self.desk.custom_size =
                    Some([previous.width.to_string(), previous.height.to_string()]);
                Some(previous)
            }
        };
    }
    pub fn target(&self) -> (u16, u16) {
        self.target_for(0, 1)
    }
    pub fn target_for(&self, index: usize, count: usize) -> (u16, u16) {
        use crate::workspace::{CHROME, CONTROL_PANEL, TILE_BAR, TILE_GAP, TILE_INSET};
        let panel = if self.panel && self.active != crate::HOME {
            CONTROL_PANEL
        } else {
            0.
        };
        let mut width = self.size.width - self.sidebar_width() - panel;
        let mut height = self.size.height - if self.full { 0. } else { CHROME };
        let tiled = !self.full && count > 1 && self.desk.layout != crate::Layout::Single;
        if tiled
            && let Some(id) = self.tabs.get(index).map(|t| t.id)
            && let Some(region) = self.mosaic_regions().get(&id)
        {
            width = region.width - 2. * TILE_INSET;
            height = region.height - TILE_BAR - 2. * TILE_INSET;
        } else if tiled {
            let cols = self.desk.layout.columns(count);
            let rows = count.div_ceil(cols);
            // Iced distributes each row's FillPortion separately, including a short last row.
            let in_row = (count - index / cols * cols).min(cols);
            width = (width - TILE_GAP * (in_row + 1) as f32) / in_row as f32 - 2. * TILE_INSET;
            height =
                (height - TILE_GAP * (rows + 1) as f32) / rows as f32 - TILE_BAR - 2. * TILE_INSET;
        }
        // Use physical pixels, align for xrdp/4:2:0, and keep tiny tiles within DISP limits.
        (
            (width * self.scale).clamp(if tiled { 200. } else { 400. }, 8192.) as u16 & !3,
            (height * self.scale).clamp(if tiled { 200. } else { 300. }, 4096.) as u16 & !1,
        )
    }
    pub fn region_target(&self, r: iced::Rectangle) -> (u16, u16) {
        use crate::workspace::{TILE_BAR, TILE_INSET};
        (
            ((r.width - 2. * TILE_INSET) * self.scale).clamp(200., 8192.) as u16 & !3,
            ((r.height - TILE_BAR - 2. * TILE_INSET) * self.scale).clamp(200., 4096.) as u16 & !1,
        )
    }
    pub fn mosaic_regions(&self) -> std::collections::BTreeMap<u64, iced::Rectangle> {
        let mut regions = std::collections::BTreeMap::new();
        let mosaic = &self.desk.mosaic;
        let size = self.grid_size();
        if let Some(g) = &mosaic.grid {
            for (p, rect) in
                g.layout()
                    .pane_regions(crate::workspace::TILE_GAP, mosaic.min_size(size), size)
            {
                if let Some(id) = g.get(p) {
                    regions.insert(*id, rect);
                }
            }
        }
        regions
    }
    pub fn track_visibility(&mut self) {
        self.sync_mosaic();
        let tiled = self.tiled();
        let now = Instant::now();
        self.trim_at = None;
        for tab in &self.tabs {
            let visible = tab.capture.active()
                || !self.minimized
                    && ((tiled && self.desk.mosaic.ids.contains(&tab.id)) || self.active == tab.id);
            if let Ok(mut frame) = tab.link.frame.lock()
                && let Some(deadline) = frame.visibility(visible, now)
            {
                self.trim_at = Some(self.trim_at.map_or(deadline, |at| at.min(deadline)));
            }
        }
    }
    pub fn schedule(&mut self) {
        self.track_visibility();
        self.resize_at =
            (self.size.width > 0. && self.size.height > 0. && self.active != crate::HOME)
                .then(|| Instant::now() + Duration::from_millis(240));
    }
    pub fn adapt(&mut self) {
        if !self
            .resize_at
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return;
        }
        self.resize_at = None;
        let tiled = self.tiled();
        let count = self.tabs.len();
        let regions = self.mosaic_regions();
        for i in 0..count {
            let t = &self.tabs[i];
            if (self.active != t.id && !self.in_mosaic(t.id))
                || !t.live()
                || t.mode != Mode::Adaptive
            {
                continue;
            }
            let target = if tiled {
                let Some(r) = regions.get(&t.id) else {
                    continue;
                };
                self.region_target(*r)
            } else {
                self.target()
            };
            let t = &mut self.tabs[i];
            if t.requested == target {
                continue;
            }
            t.requested = target;
            if t.size != [target.0 as u32, target.1 as u32] || t.resizing.is_some() {
                t.link.send(Input::Resize(target.0, target.1));
                t.resizing = Some(Instant::now());
            }
        }
    }
}
impl Tab {
    pub fn resize_status(&self) -> String {
        if self.mode != Mode::Adaptive {
            return String::new();
        }
        let (w, h) = self.requested;
        if self.size == [w as u32, h as u32] {
            return crate::tr("Resolución adaptada").into();
        }
        if self
            .resizing
            .is_some_and(|at| at.elapsed() < Duration::from_secs(3))
        {
            return localized_format!("Solicitando {w} × {h}…", "Requesting {w} × {h}…");
        }
        if self.profile.engine == Engine::IronRDP && self.fallback {
            return crate::tr("El servidor no ofrece cambio dinámico.").into();
        }
        crate::tr("El servidor conservó su resolución. Se aplica autoajuste local.").into()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_preferences_preserve_older_interface_files() {
        use crate::{Appearance, Language};
        let mut prefs: super::Preferences =
            serde_json::from_str(r#"{"mode":"Fit","folders":["Lab"]}"#).unwrap();
        assert_eq!(prefs.language, Language::Es);
        assert_eq!(prefs.appearance, Appearance::Dark);
        assert_eq!(prefs.mode, super::Mode::Fit);
        prefs.language = Language::En;
        prefs.appearance = Appearance::Light;
        let saved: super::Preferences =
            serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(saved.language, Language::En);
        assert_eq!(saved.appearance, Appearance::Light);
        assert_eq!(saved.folders, ["Lab"]);
    }

    #[test]
    fn physical_remote_target() {
        let (mut app, _) = App::boot();
        app.prefs.hide_sidebar = false;
        app.size = iced::Size::new(1367., 769.);
        assert_eq!(app.target(), (1140, 660));
        app.full = true;
        assert_eq!(app.target(), (1364, 768));
        app.active = 4;
        app.panel = true;
        app.scale = 1.25;
        assert_eq!(app.target(), (1256, 960));
    }
}
