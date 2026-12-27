//! A split tree shared by the Iced widget, RDP display control and saved spaces.
use crate::{
    App, Layout,
    workspace::{CHROME, CONTROL_PANEL, TILE_GAP},
};
use iced::{
    Point, Size,
    widget::pane_grid::{self as pg, Axis, Configuration, Node},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Leaf(usize),
    Split {
        vertical: bool,
        ratio: f32,
        a: Box<Self>,
        b: Box<Self>,
    },
}
impl Shape {
    pub fn valid(&self, count: usize) -> bool {
        fn walk(s: &Shape, seen: &mut [bool]) -> bool {
            match s {
                Shape::Leaf(i) => seen
                    .get_mut(*i)
                    .is_some_and(|v| !std::mem::replace(v, true)),
                Shape::Split { ratio, a, b, .. } => {
                    (0.0..1.0).contains(ratio) && *ratio > 0. && walk(a, seen) && walk(b, seen)
                }
            }
        }
        let mut seen = vec![false; count];
        count > 0 && walk(self, &mut seen) && seen.into_iter().all(|v| v)
    }
    fn build(&self, ids: &[u64]) -> Configuration<u64> {
        match self {
            Self::Leaf(i) => Configuration::Pane(ids[*i]),
            Self::Split {
                vertical,
                ratio,
                a,
                b,
            } => Configuration::Split {
                axis: if *vertical {
                    Axis::Vertical
                } else {
                    Axis::Horizontal
                },
                ratio: *ratio,
                a: Box::new(a.build(ids)),
                b: Box::new(b.build(ids)),
            },
        }
    }
    fn capture(node: &Node, grid: &pg::State<u64>, ids: &[u64]) -> Self {
        match node {
            Node::Pane(p) => Self::Leaf(ids.iter().position(|v| Some(v) == grid.get(*p)).unwrap()),
            Node::Split {
                axis, ratio, a, b, ..
            } => Self::Split {
                vertical: *axis == Axis::Vertical,
                ratio: *ratio,
                a: Box::new(Self::capture(a, grid, ids)),
                b: Box::new(Self::capture(b, grid, ids)),
            },
        }
    }
    // Balance the tree so long rows do not create deeply nested layouts.
    fn strip(parts: &[Self], vertical: bool, span: f32) -> Self {
        if parts.len() == 1 {
            return parts[0].clone();
        }
        let n = parts.len() / 2;
        let span = span.max(parts.len() as f32 * (TILE_GAP + 1.));
        let center = (span + TILE_GAP) * n as f32 / parts.len() as f32 - TILE_GAP / 2.;
        Self::Split {
            vertical,
            ratio: center / span,
            a: Box::new(Self::strip(&parts[..n], vertical, center - TILE_GAP / 2.)),
            b: Box::new(Self::strip(
                &parts[n..],
                vertical,
                span - center - TILE_GAP / 2.,
            )),
        }
    }
    fn preset(layout: Layout, count: usize, active: usize, size: Size) -> Self {
        let leaves = (0..count).map(Self::Leaf).collect::<Vec<_>>();
        if layout == Layout::Lead && count > 1 {
            let mut rest = leaves;
            let first = rest.remove(active);
            return Self::Split {
                vertical: true,
                ratio: 0.62,
                a: Box::new(first),
                b: Box::new(Self::strip(&rest, false, size.height)),
            };
        }
        let rows = leaves
            .chunks(layout.columns(count))
            .map(|row| Self::strip(row, true, size.width))
            .collect::<Vec<_>>();
        Self::strip(&rows, false, size.height)
    }
}

#[derive(Clone, Copy)]
pub struct TileDrag {
    pub source: u64,
    start: Point,
    pub moving: bool,
    pub target: Option<u64>,
}

#[derive(Default)]
pub struct Mosaic {
    pub tile_drag: Option<TileDrag>,
    pub dragging: Option<pg::Split>,
    pub grid: Option<pg::State<u64>>,
    pub ids: Vec<u64>,
    pub preset: Layout,
    pub space: Option<String>,
}
impl Mosaic {
    pub fn install(&mut self, ids: Vec<u64>, shape: &Shape, preset: Layout, space: Option<String>) {
        debug_assert!(shape.valid(ids.len()));
        self.dragging = None;
        self.tile_drag = None;
        self.grid = Some(pg::State::with_configuration(shape.build(&ids)));
        self.ids = ids;
        self.preset = preset;
        self.space = space;
    }
    // Move pane IDs in the split tree only. The member order backs the saved
    // leaf indices and the live sessions keep their original tabs and focus.
    fn swap(&mut self, from: u64, to: u64) -> bool {
        let Some(grid) = self.grid.as_mut() else {
            return false;
        };
        let pane = |id| grid.iter().find_map(|(p, &v)| (v == id).then_some(*p));
        let (Some(a), Some(b)) = (pane(from), pane(to)) else {
            return false;
        };
        grid.swap(a, b);
        true
    }
    pub fn snapshot(&self) -> Option<Shape> {
        self.grid
            .as_ref()
            .map(|g| Shape::capture(g.layout(), g, &self.ids))
    }
    pub fn reset(&mut self, ids: Vec<u64>, layout: Layout, active: u64, size: Size) {
        if ids.is_empty() {
            *self = Self::default();
            return;
        }
        let index = ids.iter().position(|v| *v == active).unwrap_or(0);
        let shape = Shape::preset(layout, ids.len(), index, size);
        self.install(ids, &shape, layout, self.space.clone());
    }
    pub fn min_size(&self, size: Size) -> f32 {
        // No panel can demand more space than a narrow window can supply.
        let n = self.ids.len().max(1) as f32;
        ((size.width.min(size.height) + TILE_GAP) / n - TILE_GAP).clamp(0., 96.)
    }
    pub fn resize(&mut self, event: pg::ResizeEvent) {
        if let Some(g) = &mut self.grid
            && event.ratio.is_finite()
        {
            g.resize(event.split, event.ratio.clamp(0.01, 0.99));
        }
    }
}
impl App {
    // The native window keeps the mouse grab even when the pointer crosses
    // a remote surface or leaves the widget. Use the same split geometry as
    // PaneGrid, which also handles touch and draws the resize affordance.
    fn mosaic_input(&self) -> bool {
        self.tiled()
            && !self.local_input()
            && !self.settings
            && !self.switcher
            && self.confirm.is_none()
    }
    fn grid_point(&self, point: Point) -> Point {
        Point::new(
            point.x - self.sidebar_width() - TILE_GAP,
            point.y - 2. * crate::workspace::BAR - TILE_GAP,
        )
    }
    pub fn mosaic_pointer(&mut self, point: Point, press: bool) {
        if !self.mosaic_input() {
            self.desk.mosaic.dragging = None;
            self.desk.mosaic.tile_drag = None;
            return;
        }
        let point = self.grid_point(point);
        if press && let Some(source) = self.tile_at(point, true) {
            if let Some(t) = self.current() {
                t.release_input();
            }
            self.desk.mosaic.tile_drag = Some(TileDrag {
                source,
                start: point,
                moving: false,
                target: None,
            });
            return;
        }
        if let Some(mut drag) = self.desk.mosaic.tile_drag {
            drag.moving |= drag.start.distance(point) >= 6.;
            if drag.moving {
                drag.target = self.tile_at(point, false).filter(|id| *id != drag.source);
            }
            self.desk.mosaic.tile_drag = Some(drag);
            return;
        }
        let size = self.grid_size();
        let grid = &mut self.desk.mosaic;
        let Some(state) = &grid.grid else { return };
        let splits = state
            .layout()
            .split_regions(TILE_GAP, grid.min_size(size), size);
        if press {
            grid.dragging = splits.iter().find_map(|(id, (axis, area, ratio))| {
                axis.split_line_bounds(*area, *ratio, TILE_GAP)
                    .contains(point)
                    .then_some(*id)
            });
        } else if let Some(split) = grid.dragging
            && let Some((axis, area, _)) = splits.get(&split)
        {
            let ratio = match axis {
                Axis::Horizontal => (point.y - area.y) / area.height,
                Axis::Vertical => (point.x - area.x) / area.width,
            };
            let _ = self.work(crate::Action::Split(pg::ResizeEvent { split, ratio }));
        }
    }
    pub fn finish_tile_drag(&mut self) -> crate::Job {
        let Some(drag) = self.desk.mosaic.tile_drag.take() else {
            return iced::Task::none();
        };
        if !self.mosaic_input() {
            return iced::Task::none();
        }
        let point = self.grid_point(self.placement.cursor);
        if !drag.moving && self.tile_at(point, true) == Some(drag.source) {
            return self.route(crate::Message::Select(drag.source));
        }
        if let Some(target) = drag.target
            && self.tile_at(point, false) == Some(target)
            && self.desk.mosaic.swap(drag.source, target)
        {
            self.schedule();
            return self.save_tile_positions();
        }
        iced::Task::none()
    }
    pub fn grid_size(&self) -> Size {
        let panel = if self.panel && self.active != crate::HOME {
            CONTROL_PANEL
        } else {
            0.
        };
        Size::new(
            (self.size.width - self.sidebar_width() - panel - 2. * TILE_GAP).max(1.),
            (self.size.height - CHROME - 2. * TILE_GAP).max(1.),
        )
    }
    pub fn sync_mosaic(&mut self) {
        let size = self.grid_size();
        let grid = &mut self.desk.mosaic;
        if self.desk.layout == Layout::Single || self.full || self.active == crate::HOME {
            grid.dragging = None;
            grid.tile_drag = None;
        }
        if self.tabs.is_empty() {
            *grid = Mosaic::default();
            return;
        }
        // Opening a saved subset keeps other connections alive in their tabs.
        let ids = if grid.space.is_some() {
            grid.ids
                .iter()
                .copied()
                .filter(|id| self.tabs.iter().any(|t| t.id == *id))
                .collect::<Vec<_>>()
        } else {
            self.tabs.iter().map(|t| t.id).collect()
        };
        if ids.is_empty()
            || (self.desk.layout != Layout::Single
                && self.active != crate::HOME
                && !ids.contains(&self.active))
        {
            grid.space = None;
            grid.reset(
                self.tabs.iter().map(|t| t.id).collect(),
                grid.preset,
                self.active,
                size,
            );
        } else if ids != grid.ids {
            grid.reset(ids, grid.preset, self.active, size);
        }
    }
    pub fn in_mosaic(&self, id: u64) -> bool {
        self.tiled() && self.desk.mosaic.ids.contains(&id)
    }
    pub fn show_mosaic(&mut self, preset: Option<Layout>) -> crate::Job {
        if self.tabs.is_empty() {
            return iced::Task::none();
        }
        self.panel = false;
        self.sync_mosaic();
        let active = self.active().map_or(self.desk.mosaic.ids[0], |t| t.id);
        let size = self.grid_size();
        let grid = &mut self.desk.mosaic;
        if !grid.ids.contains(&active) {
            grid.space = None;
            grid.reset(
                self.tabs.iter().map(|t| t.id).collect(),
                Layout::Grid,
                active,
                size,
            );
        }
        if let Some(layout) = preset {
            grid.reset(grid.ids.clone(), layout, active, size);
        }
        self.desk.layout = grid.preset;
        self.select(active);
        if self.full {
            self.fullscreen()
        } else {
            iced::Task::none()
        }
    }
}
