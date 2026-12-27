//! Compact native shell based on the user's multi-session design.
use super::*;
use crate::workspace::{
    Action::*, BAR, Dialog, RAIL, STATUS, Scope, TILE_BAR, TILE_GAP, TILE_INSET,
};
use iced::widget::column;
const SMALL_BUTTON_WIDTH: f32 = 30.;
const TILE_ACTION_GAP: f32 = 2.;
const TILE_PADDING: u16 = 6;
const SHOW_DETACH: f32 = 340.;
const SHOW_CONTROLS: f32 = 180.;

fn small_button(path: &str, label: &str, msg: Message, active: bool) -> El<'static> {
    tip(
        btn(
            container(icon(
                path,
                if active {
                    colors().link
                } else {
                    colors().muted
                },
            ))
            .center_x(SMALL_BUTTON_WIDTH)
            .center_y(28),
            msg,
            if active { colors().selected } else { NONE },
        ),
        label,
    )
}
fn status_color(t: &Tab) -> Color {
    if t.error.is_some() || t.capture.active() {
        colors().err
    } else if t.live() {
        colors().ok
    } else {
        colors().warn
    }
}
fn profile_action(a: &App, p: &Profile) -> &'static str {
    if let Some(tab) = a.matching_tab(p).filter(|t| t.error.is_none()) {
        if a.windows.values().any(|w| w.active == tab.id) {
            tr("Ir a la ventana independiente")
        } else {
            tr("Ir a sesión")
        }
    } else if !p.username.trim().is_empty() && p.credential_id.is_some() {
        tr("Conectar con la contraseña guardada")
    } else {
        tr("Abrir conexión")
    }
}
fn input_box(a: &App, kind: Field) -> El<'static> {
    let compact = a.size.width - a.sidebar_width() < 920. && a.active != HOME;
    let (glyph, hint, value, id, input, submit): (_, _, &str, _, fn(String) -> Message, _) =
        match kind {
            Field::Search => (
                "search",
                tr("Buscar equipos…"),
                &a.filter,
                "filter",
                Filter,
                Work(StopEditing),
            ),
            Field::Quick => (
                "bolt",
                if compact {
                    tr("Host o IP")
                } else {
                    tr("Conexión rápida · Host o IP")
                },
                &a.desk.quick,
                "quick",
                |s| Work(QuickInput(s)),
                Work(QuickOpen),
            ),
        };
    let focus = a.desk.field == Some(kind);
    let contents: El = if focus {
        field(hint, value, input)
            .id(id)
            .on_submit(submit)
            .size(13)
            .padding(0)
            .style(|_, _| text_input::Style {
                background: colors().bg.into(),
                border: Border::default(),
                icon: colors().muted,
                placeholder: colors().muted,
                value: colors().text,
                selection: colors().selected,
            })
            .into()
    } else {
        txt(
            if value.is_empty() {
                hint.to_string()
            } else {
                short(
                    value,
                    if kind == Field::Quick && !compact {
                        23
                    } else {
                        16
                    },
                )
            },
            13,
            if value.is_empty() {
                colors().muted
            } else {
                colors().text
            },
        )
        .wrapping(iced::widget::text::Wrapping::None)
        .width(Fill)
        .into()
    };
    let mut items = row![
        icon(glyph, if focus { colors().link } else { colors().muted }),
        container(contents).width(Fill).clip(true)
    ]
    .width(Fill)
    .align_y(Center)
    .spacing(6);
    if !value.is_empty() {
        items = items.push(small_button("x", tr("Borrar"), input(String::new()), false));
    }
    let inner = container(items)
        .padding([0, 8])
        .center_y(32)
        .width(Fill)
        .style(move |_| {
            box_style(
                colors().bg,
                if focus { colors().focus } else { colors().line },
            )
        });
    mouse_area(inner)
        .on_press(Work(Focus(kind)))
        .interaction(mouse::Interaction::Text)
        .into()
}
fn preview(shape: &mosaic::Shape, focus: usize, small: bool) -> El<'static> {
    use mosaic::Shape;
    match shape {
        Shape::Leaf(index) => {
            let active = *index == focus;
            let bg = match (small, active) {
                (true, true) => colors().link,
                (true, false) => colors().muted,
                (false, true) => colors().cta,
                (false, false) => colors().selected,
            };
            let label: El = if small {
                space().into()
            } else {
                bold(
                    index + 1,
                    12,
                    if active { Color::WHITE } else { colors().text },
                )
                .into()
            };
            container(label)
                .center_x(Fill)
                .center_y(Fill)
                .style(move |_| {
                    surface(bg).border(iced::border::rounded(if small { 1 } else { 3 }))
                })
                .into()
        }
        Shape::Split {
            vertical,
            ratio,
            a,
            b,
        } => {
            let portion = (ratio * 1000.).round() as u16;
            let a = container(preview(a, focus, small));
            let b = container(preview(b, focus, small));
            let spacing = if small { 1 } else { 3 };
            if *vertical {
                row![
                    a.width(FillPortion(portion)),
                    b.width(FillPortion(1000 - portion))
                ]
                .spacing(spacing)
                .height(Fill)
                .width(Fill)
                .into()
            } else {
                column![
                    a.height(FillPortion(portion)),
                    b.height(FillPortion(1000 - portion))
                ]
                .spacing(spacing)
                .width(Fill)
                .height(Fill)
                .into()
            }
        }
    }
}
fn space_list(a: &App) -> El<'static> {
    let mut title = row![
        pad(4.),
        bold(tr("ESPACIOS DE TRABAJO"), 11, colors().muted),
        gap()
    ]
    .align_y(Center)
    .height(28);
    if !a.tabs.is_empty() && !a.desk.spaces.items.is_empty() {
        title = title.push(small_button(
            "save-space",
            tr("Guardar espacio de trabajo"),
            Work(Show(Dialog::SaveSpace)),
            false,
        ));
    }
    let mut list = Column::new().spacing(2);
    if a.desk.spaces.unreadable {
        list = list.push(txt(
            tr("No se pudieron leer los espacios de trabajo."),
            12,
            colors().err,
        ));
    } else if a.desk.spaces.items.is_empty() {
        list = list.push(
            action(
                "layers",
                tr("Guardar distribución"),
                Work(Show(Dialog::SaveSpace)),
                colors().link,
                NONE,
            )
            .width(Fill),
        );
    }
    for (i, item) in a.desk.spaces.items.iter().enumerate() {
        let selected = a.desk.mosaic.space.as_ref() == Some(&item.name)
            && a.desk.mosaic.ids.contains(&a.active);
        let label = row![
            container(preview(&item.shape, item.focus, true))
                .width(19)
                .height(15),
            txt(
                short(&item.name, 16),
                13,
                if selected {
                    colors().link
                } else {
                    colors().text
                }
            )
            .wrapping(iced::widget::text::Wrapping::None),
            gap(),
            txt(item.len(), 12, colors().muted)
        ]
        .align_y(Center)
        .spacing(8);
        list = list.push(
            row![
                container(tip(
                    btn(
                        container(label).center_y(32).width(Fill).padding([0, 8]),
                        Work(OpenSpace(i)),
                        if selected { colors().selected } else { NONE }
                    )
                    .width(Fill),
                    &item.name
                ))
                .width(Fill),
                small_button(
                    "trash",
                    tr("Eliminar espacio"),
                    Work(Show(Dialog::DeleteSpace(i))),
                    false
                )
            ]
            .align_y(Center)
            .spacing(2),
        );
    }
    let max = (a.size.height * 0.18).clamp(34., 170.);
    column![line(), title, container(scroller(list)).max_height(max)]
        .spacing(3)
        .into()
}
fn sidebar(a: &App) -> El<'_> {
    let title = row![
        logo(26.),
        bold(tr("Conexiones"), 17, colors().text),
        gap(),
        small_button("sidebar", tr("Ocultar panel"), Work(Sidebar), false)
    ]
    .align_y(Center)
    .spacing(8)
    .padding([0, 4])
    .height(BAR);
    let new = btn(
        container(
            row![
                icon("plus", Color::WHITE),
                bold(tr("Nueva conexión"), 13, Color::WHITE)
            ]
            .align_y(Center)
            .spacing(8),
        )
        .center_x(Fill)
        .center_y(32),
        OpenNew,
        colors().cta,
    );
    let mut top = column![title, new, input_box(a, Field::Search), v(0.)].spacing(8);
    let mut filters = Column::new().spacing(2);
    for (kind, glyph, name) in [
        (Scope::All, "monitor", tr("Todos los equipos")),
        (Scope::Favorites, "star", tr("Favoritos")),
        (Scope::Recent, "clock", tr("Recientes")),
    ] {
        let active = a.desk.scope == kind;
        let c = if active { colors().link } else { colors().text };
        let summary = row![
            icon(glyph, colors().link),
            txt(name, 13, c),
            gap(),
            txt(a.matching(kind).len(), 12, c)
        ]
        .align_y(Center)
        .spacing(8);
        filters = filters.push(
            btn(
                container(summary).center_y(32).padding([0, 8]),
                Work(FilterBy(kind)),
                if active { colors().selected } else { NONE },
            )
            .width(Fill),
        )
    }
    top = top.push(filters).push(line()).push(
        row![
            pad(4.),
            bold(
                match a.desk.scope {
                    Scope::All => tr("CARPETAS"),
                    Scope::Favorites => tr("FAVORITOS"),
                    Scope::Recent => tr("RECIENTES"),
                },
                11,
                colors().muted
            ),
            gap(),
            small_button(
                "refresh",
                tr("Comprobar puertos de los equipos guardados"),
                CheckNow,
                a.monitor.checking()
            ),
            small_button(
                "add-folder",
                tr("Nueva carpeta"),
                Work(Show(Dialog::Folder)),
                false
            )
        ]
        .align_y(Center),
    );
    let mut tree = Column::new().spacing(2);
    let entries = a.matching(a.desk.scope);
    let grouped = a.desk.scope == Scope::All && a.filter.trim().is_empty();
    enum Item<'a> {
        Group(&'a str, usize, bool),
        Entry(usize),
    }
    let mut items = Vec::new();
    if grouped {
        let mut groups: std::collections::BTreeMap<&str, Vec<usize>> = a
            .folders()
            .into_iter()
            .map(|name| (name, Vec::new()))
            .collect();
        for &i in &entries {
            groups.entry(&a.saved[i].folder).or_default().push(i);
        }
        let ungrouped = groups.remove("");
        for (folder, indices) in groups.into_iter().chain(ungrouped.map(|v| ("", v))) {
            let folded = a.desk.folded.contains(folder);
            items.push(Item::Group(folder, indices.len(), folded));
            if !folded {
                items.extend(indices.into_iter().map(Item::Entry));
            }
        }
    } else {
        items.extend(entries.iter().copied().map(Item::Entry));
    }
    let visible = Rows::new(a, List::Sidebar, items.len(), 32., a.size.height);
    tree = Rows::pad(tree, visible.before, 2.);
    for item in items.drain(visible.range) {
        match item {
            Item::Group(folder, count, folded) => {
                let head = row![
                    icon(if folded { "rt" } else { "chev" }, colors().muted),
                    icon("folder", colors().link),
                    bold(
                        if folder.is_empty() {
                            tr("Sin carpeta").into()
                        } else {
                            short(folder, 15)
                        },
                        13,
                        colors().text
                    ),
                    gap(),
                    txt(count, 12, colors().muted)
                ]
                .spacing(5)
                .align_y(Center);
                tree = tree.push(
                    btn(
                        container(head).padding([0, 4]).center_y(30),
                        Work(Fold(folder.into())),
                        NONE,
                    )
                    .width(Fill),
                );
            }
            Item::Entry(i) => {
                let p = &a.saved[i];
                let open = a.matching_tab(p);
                let (status, color) = availability(a, p);
                let active =
                    open.is_some_and(|t| t.id == a.active) || (a.form_open && a.editing == Some(i));
                let c = if active { colors().link } else { colors().text };
                let label = row![
                    pad(if grouped { 18. } else { 2. }),
                    icon("monitor", colors().link),
                    txt(short(&p.name, 16), 13, c)
                        .wrapping(iced::widget::text::Wrapping::None)
                        .width(Fill),
                    dot(if a.status(p) == crate::availability::Status::Unknown {
                        colors().edge
                    } else {
                        color
                    })
                ]
                .spacing(6)
                .align_y(Center);
                let entry = tip(
                    btn(
                        container(label).center_y(30).width(Fill),
                        Work(Browse(i)),
                        NONE,
                    )
                    .width(Fill),
                    &format!(
                        "{} · {} · {} · {}",
                        p.name,
                        p.server,
                        status,
                        profile_action(a, p)
                    ),
                );
                let edit = small_button("pen", tr("Editar perfil"), Open(i), false);
                tree = tree.push(
                    container(row![entry, edit].align_y(Center)).style(move |_| {
                        surface(if active { colors().selected } else { NONE })
                            .border(iced::border::rounded(6))
                    }),
                );
            }
        }
    }
    tree = Rows::pad(tree, visible.after, 2.);
    if entries.is_empty() {
        tree = tree.push(
            container(txt(
                if a.saved.is_empty() {
                    tr("Guarda una conexión para verla aquí.")
                } else {
                    tr("Sin resultados")
                },
                13,
                colors().muted,
            ))
            .padding(8),
        );
    }
    let mut bottom = Column::new().spacing(4);
    if !a.desk.spaces.items.is_empty()
        || a.desk.spaces.unreadable
        || (!a.tabs.is_empty() && a.size.height >= 660.)
    {
        bottom = bottom.push(space_list(a));
    }
    let bottom = bottom.push(
        column![
            line(),
            action(
                "swap",
                tr("Importar / Exportar"),
                Work(Show(Dialog::Import)),
                colors().text,
                NONE
            )
            .width(Fill),
            row![
                action("gear", tr("Configuración"), Settings, colors().text, NONE).width(Fill),
                small_button(
                    "clock",
                    tr("Historial y diagnóstico"),
                    History(crate::history::Action::Open),
                    false
                ),
                small_button(
                    "command",
                    &a.prefs.bindings.hint(Cmd::Palette, "Paleta de comandos"),
                    Commands(crate::commands::Action::Open),
                    false
                ),
            ]
            .align_y(Center)
        ]
        .spacing(4),
    );
    let scrollbar = scrollable::Scrollbar::new().width(4).scroller_width(4);
    let entries = scrollable(tree)
        .id("profile-tree")
        .on_scroll(|v| Scrolled(List::Sidebar, v.absolute_offset().y))
        .direction(scrollable::Direction::Vertical(scrollbar))
        .spacing(3)
        .height(Fill)
        .width(Fill);
    let rail = container(column![top, entries, bottom].spacing(6))
        .padding(iced::Padding::ZERO.left(8).right(8).bottom(8))
        .width(RAIL - 1.)
        .height(Fill)
        .style(|_| surface(colors().side));
    row![
        rail,
        container(space())
            .width(1)
            .height(Fill)
            .style(|_| surface(colors().line))
    ]
    .into()
}
fn tab(
    label: &str,
    id: Option<u64>,
    active: bool,
    content: El<'static>,
    w: f32,
    close: bool,
) -> El<'static> {
    let c = if active { colors().link } else { colors().text };
    let choose = match id {
        Some(id) => Select(id),
        None => Work(ResumeMosaic),
    };
    let room = (w - if close { 59. } else { 36. }).max(26.);
    let name = txt(short(label, (room / 6.9) as usize), 13, c)
        .width(Fill)
        .wrapping(iced::widget::text::Wrapping::None);
    let face = container(row![content, name].spacing(6).align_y(Center))
        .padding(iced::Padding::ZERO.left(9))
        .width(Fill)
        .height(37)
        .align_y(Center);
    let main = if id.is_some_and(|id| id != HOME) {
        let hint = if close {
            tr("Arrastra fuera para separar")
        } else {
            tr("Arrastra a la ventana principal para reintegrar")
        };
        tip(
            mouse_area(face).interaction(mouse::Interaction::Grab),
            &format!("{label} · {hint}"),
        )
    } else {
        tip(btn(face, choose, NONE).width(Fill), label)
    };
    let mut tab = row![main].height(BAR - 2.).align_y(Center);
    if let Some(id) = id
        && close
    {
        tab = tab.push(small_button(
            "x",
            tr("Cerrar pestaña"),
            Disconnect(id),
            false,
        ))
    }
    let mark = container(space())
        .width(Fill)
        .height(2)
        .style(move |_| surface(if active { colors().focus } else { NONE }));
    let tile = container(column![tab, mark]).width(w).style(move |_| {
        surface(if active {
            colors().selected
        } else {
            colors().side
        })
    });
    row![
        tile,
        container(space())
            .height(BAR)
            .width(1)
            .style(|_| surface(colors().line))
    ]
    .into()
}
const DETACHED_TAB: f32 = 212.;
struct TabStrip {
    start: f32,
    skip: usize,
    capacity: usize,
    width: f32,
    plus_x: f32,
}

// The button and its menu share the same geometry, including when the
// visible slice of tabs changes on resize or the sidebar collapses.
fn tab_strip(a: &App) -> TabStrip {
    let count = a.tabs.len();
    let rail = a.sidebar_width();
    let start = rail
        + if rail == 0. { 30. } else { 0. }
        + if a.active == HOME { 111. } else { 30. }
        + if count == 0 { 0. } else { 99. };
    let room = (a.size.width - start - 250.).max(120.);
    let capacity = (room / 108.).floor().max(1.) as usize;
    let shown = count.min(capacity);
    let width = (room / shown.max(1) as f32 - 1.).clamp(106., 148.);
    let active = a
        .tabs
        .iter()
        .position(|t| t.id == a.active)
        .unwrap_or(count);
    let skip = (active + 1)
        .saturating_sub(capacity)
        .min(count.saturating_sub(capacity));
    TabStrip {
        start,
        skip,
        capacity,
        width,
        plus_x: start + shown as f32 * (width + 1.),
    }
}

impl App {
    // Iced can batch a press and CursorLeft into the same redraw. Hit test
    // at the time of the press, using the same visible slice as the header.
    pub fn tab_at(&self, p: iced::Point) -> Option<u64> {
        let top = if self.maximized || self.full { 0. } else { 4. };
        if !(top..BAR - 2.).contains(&p.y)
            || self.desk.drawer
            || (self.full
                && self.active().is_some_and(Tab::live)
                && !(self.tools && self.prefs.reveal))
        {
            return None;
        }
        if self.detached {
            return (top..DETACHED_TAB).contains(&p.x).then_some(self.active);
        }
        let strip = tab_strip(self);
        if !(strip.start..strip.plus_x).contains(&p.x) {
            return None;
        }
        let delta = p.x - strip.start;
        let step = strip.width + 1.;
        // The last 30 pixels are the separate disconnect button.
        if delta % step >= strip.width - 30. {
            return None;
        }
        self.tabs
            .get(strip.skip + (delta / step) as usize)
            .map(|tab| tab.id)
    }
}

fn header(a: &App) -> El<'_> {
    let mut bar = Row::new().height(BAR).align_y(Center);
    if a.detached
        && let Some(t) = a.active()
    {
        bar = bar.push(tab(
            &t.profile.name,
            Some(t.id),
            true,
            dot(status_color(t)),
            DETACHED_TAB,
            false,
        ));
        return window_buttons(a, bar, false);
    }
    let hidden = a.sidebar_width() == 0.;
    if hidden {
        bar = bar.push(small_button(
            "sidebar",
            tr("Mostrar conexiones"),
            Work(Sidebar),
            false,
        ))
    }
    let mosaic = a.tiled();
    let home_icon = if hidden { "logo" } else { "home" };
    if a.active == HOME {
        bar = bar.push(tab(
            tr("Equipos"),
            Some(HOME),
            true,
            icon(home_icon, colors().link),
            110.,
            false,
        ));
    } else {
        bar = bar.push(small_button(
            home_icon,
            tr("Equipos guardados"),
            Select(HOME),
            false,
        ));
    }
    if !a.tabs.is_empty() {
        bar = bar.push(tab(
            tr("Mosaico"),
            None,
            mosaic,
            icon("grid", colors().link),
            98.,
            false,
        ))
    }
    let TabStrip {
        capacity,
        width,
        skip,
        ..
    } = tab_strip(a);
    for t in a.tabs.iter().skip(skip).take(capacity) {
        bar = bar.push(tab(
            &t.profile.name,
            Some(t.id),
            !mosaic && a.active == t.id,
            dot(status_color(t)),
            width,
            true,
        ))
    }
    bar = bar.push(if a.desk.tab_menu.is_some() {
        container(icon("plus", colors().link))
            .center_x(CONTROL_HEIGHT)
            .center_y(CONTROL_HEIGHT)
            .style(|_| box_style(colors().selected, colors().edge))
            .into()
    } else {
        ib(
            "plus",
            &a.prefs.bindings.hint(Cmd::Open, "Abrir conexión"),
            ShowTabMenu,
            colors().text,
        )
    });
    let total = a.all_tabs().count();
    if total > 0 {
        bar = bar.push(tip(
            btn(
                container(
                    row![txt(total, 12, colors().link), icon("chev", colors().muted)]
                        .spacing(3)
                        .align_y(Center),
                )
                .center_x(46)
                .center_y(30),
                Switch,
                colors().raised,
            ),
            &a.prefs.bindings.hint(Cmd::Switch, "Sesiones"),
        ));
    }
    window_buttons(a, bar, hidden)
}

fn window_buttons<'a>(a: &App, mut bar: Row<'a, Message>, hidden: bool) -> El<'a> {
    bar = bar.push(
        mouse_area(container(space()).width(Fill).height(BAR))
            .on_press(Drag)
            .on_double_click(Maximize),
    );
    if !a.detached && a.updates.badge() {
        bar = bar.push(small_button(
            "download",
            tr("Actualizaciones"),
            Updates(updates::Action::Open),
            true,
        ));
    }
    if hidden {
        bar = bar.push(small_button("gear", tr("Configuración"), Settings, false));
    }
    for (glyph, msg, label) in [
        ("minus", Minimize, tr("Minimizar")),
        (
            if a.maximized || a.full {
                "restore"
            } else {
                "max"
            },
            Maximize,
            tr("Maximizar o restaurar"),
        ),
        (
            "x",
            Exit,
            if a.detached {
                tr("Cerrar ventana y reintegrar la sesión")
            } else {
                tr("Cerrar ventana")
            },
        ),
    ] {
        bar = bar.push(tip(
            btn(
                container(icon(glyph, colors().muted))
                    .center_x(36)
                    .center_y(36),
                msg,
                NONE,
            ),
            label,
        ));
    }
    container(bar)
        .width(Fill)
        .style(|_| surface(colors().side))
        .into()
}
pub(super) fn tab_menu<'a>(a: &App, menu: &workspace::TabMenu, body: El<'a>) -> El<'a> {
    const WIDTH: f32 = 364.;
    const ROW: f32 = 46.;
    let x = tab_strip(a).plus_x.min(a.size.width - WIDTH - 8.).max(8.);
    let input = field(tr("Buscar conexión…"), &menu.query, TabQuery)
        .id("tab-query")
        .on_submit_maybe(None)
        .size(14)
        .padding([6, 0])
        .style(|_, _| text_input::Style {
            background: colors().panel.into(),
            border: Border::default(),
            icon: colors().muted,
            placeholder: colors().muted,
            value: colors().text,
            selection: colors().selected,
        });
    let search = row![
        icon("search", colors().focus),
        input,
        btn(keycap("Esc"), CloseTabMenu, NONE)
    ]
    .align_y(Center)
    .spacing(9)
    .padding([6, 12]);

    let mut list = Column::new().width(Fill);
    if menu.entries.is_empty() {
        list = list.push(
            container(txt(
                if a.saved.is_empty() {
                    tr("Sin conexiones guardadas")
                } else {
                    tr("Sin coincidencias")
                },
                13,
                colors().muted,
            ))
            .center_x(Fill)
            .center_y(56),
        );
    }
    let visible = Rows::new(a, List::Picker, menu.entries.len(), ROW, ROW * 7.);
    list = Rows::pad(list, visible.before, 0.);
    for row in visible.range {
        let i = menu.entries[row];
        let p = &a.saved[i];
        let open = a.matching_tab(p).filter(|t| t.error.is_none());
        let selected = menu.selected == row;
        let detail = if p.username.is_empty() {
            p.server.clone()
        } else {
            format!("{} · {}", p.server, p.username)
        };
        let title = if p.name.is_empty() {
            &p.server
        } else {
            &p.name
        };
        let single = iced::widget::text::Wrapping::None;
        let info = column![
            bold(
                short(title, if open.is_some() { 23 } else { 32 }),
                13,
                colors().text
            )
            .wrapping(single),
            txt(
                short(&detail, if open.is_some() { 28 } else { 41 }),
                12,
                colors().muted
            )
            .wrapping(single)
        ]
        .spacing(1)
        .width(Fill);
        let mut entry = row![
            if p.favorite {
                icon("star", colors().warn)
            } else {
                icon("monitor", colors().link)
            },
            info
        ]
        .align_y(Center)
        .spacing(10);
        if let Some(tab) = open {
            entry = entry.push(txt(
                if tab.live() {
                    tr("En sesión")
                } else {
                    tr("Conectando")
                },
                12,
                status_color(tab),
            ));
        }
        entry = entry.push(if selected {
            icon("enter", colors().link)
        } else {
            icon("rt", colors().muted)
        });
        list = list.push(
            btn(
                container(entry).center_y(ROW).padding([0, 9]).width(Fill),
                Work(Browse(i)),
                if selected { colors().selected } else { NONE },
            )
            .width(Fill),
        );
    }
    list = Rows::pad(list, visible.after, 0.);
    let results = container(
        scroller(list)
            .on_scroll(|v| Scrolled(List::Picker, v.absolute_offset().y))
            .id("tab-results")
            .height(Length::Shrink),
    )
    .max_height((a.size.height - BAR - 128.).clamp(ROW, ROW * 7.))
    .padding(6);
    let new_selected = menu.selected == menu.entries.len();
    let mut new = row![
        icon("plus", colors().link),
        bold(tr("Nueva conexión"), 13, colors().link),
        gap()
    ]
    .align_y(Center)
    .spacing(10);
    if new_selected {
        new = new.push(icon("enter", colors().link));
    }
    let create = container(
        btn(
            container(new).width(Fill).center_y(34).padding([0, 9]),
            OpenNew,
            if new_selected {
                colors().selected
            } else {
                NONE
            },
        )
        .width(Fill),
    )
    .padding(6);
    let popup = container(column![search, line(), results, line(), create])
        .width(WIDTH)
        .padding(1)
        .style(|_| {
            surface(colors().panel)
                .border(iced::border::rounded(9).width(1).color(colors().edge))
                .shadow(iced::Shadow {
                    color: Color::BLACK.scale_alpha(0.35),
                    offset: iced::Vector::new(0., 5.),
                    blur_radius: 18.,
                })
        });
    let outside = mouse_area(container(space()).width(Fill).height(Fill)).on_press(CloseTabMenu);
    stack![
        body,
        opaque(outside),
        iced::widget::pin(opaque(popup)).x(x).y(BAR + 2.),
    ]
    .into()
}

fn quick(a: &App) -> Row<'static, Message> {
    row![
        container(input_box(a, Field::Quick))
            .width(FillPortion(2))
            .max_width(370),
        btn(
            container(
                row![
                    bold(tr("Conectar"), 13, colors().link),
                    icon("rt", colors().link)
                ]
                .spacing(6)
                .align_y(Center)
            )
            .padding([0, 12])
            .center_y(CONTROL_HEIGHT),
            Work(QuickOpen),
            colors().selected
        )
    ]
    .spacing(6)
    .align_y(Center)
}
fn tools<'a>(a: &'a App, t: &'a Tab) -> El<'a> {
    let modes = [
        (
            Layout::Grid,
            "grid",
            tr("Igualar paneles · Arrastra los separadores para ajustar el tamaño"),
        ),
        (
            Layout::Lead,
            "lead",
            tr("Ampliar la sesión activa a la izquierda"),
        ),
        (Layout::Columns, "columns", tr("Dividir en columnas")),
        (Layout::Rows, "rows", tr("Dividir en filas")),
    ];
    let mut layout = Row::new().spacing(2).align_y(Center);
    for (mode, path, hint) in modes {
        layout = layout.push(small_button(
            path,
            hint,
            Work(LayoutMode(mode)),
            a.desk.layout == mode && !a.full,
        ));
    }
    if a.desk.mosaic.ids.len() < a.tabs.len() {
        layout = layout.push(small_button(
            "layers",
            tr("Mostrar todas las pestañas en el mosaico"),
            Work(AllPanes),
            false,
        ));
    }
    let layout = container(layout)
        .padding(2)
        .style(|_| box_style(colors().bg, colors().line));
    let swapping = a.desk.mosaic.tile_drag.is_some_and(|d| d.moving);
    if swapping || a.dragging() || a.windows.values().any(App::dragging) {
        let (glyph, hint) = if swapping {
            (
                "swap",
                tr("Suelta sobre otro panel para intercambiar posiciones"),
            )
        } else if a.detached {
            (
                "attach",
                tr("Suelta en la ventana principal para reintegrar"),
            )
        } else if a.dragging() {
            ("detach", tr("Suelta fuera de la ventana para separar"))
        } else {
            ("attach", tr("Suelta aquí para reintegrar la sesión"))
        };
        return container(
            row![
                icon(glyph, colors().link),
                bold(hint, 13, colors().link),
                gap(),
                keycap("Esc"),
                txt(tr("Cancelar"), 12, colors().muted)
            ]
            .align_y(Center)
            .spacing(8),
        )
        .height(BAR)
        .width(Fill)
        .padding([0, 14])
        .align_y(Center)
        .style(|_| surface(colors().selected))
        .into();
    }
    let mut controls = if a.detached {
        row![
            tip(
                action(
                    "attach",
                    tr("Reintegrar"),
                    Transfer(t.id),
                    colors().link,
                    colors().selected
                ),
                tr("Volver a la ventana principal sin desconectar")
            ),
            gap()
        ]
        .align_y(Center)
    } else {
        let quick = if a.size.width - a.sidebar_width() < 835. {
            Row::new().align_y(Center)
        } else {
            quick(a)
        };
        quick
            .push(gap())
            .push(layout)
            .push(small_button(
                "save-space",
                tr("Guardar espacio de trabajo"),
                Work(Show(Dialog::SaveSpace)),
                false,
            ))
            .push(divider())
            .push(small_button(
                "detach",
                tr("Separar en otra ventana"),
                Transfer(t.id),
                false,
            ))
    };
    if t.live() {
        if t.capture.active() {
            controls = controls.push(tip(
                btn(
                    container(bold("REC", 11, colors().err)).padding([6, 8]),
                    Media(t.id, crate::capture::Action::Toggle),
                    colors().raised,
                ),
                tr("Detener grabación"),
            ));
        }
        let keyboard = if a.capture {
            a.prefs
                .bindings
                .hint(Cmd::Capture, "Liberar atajos del sistema")
        } else {
            a.prefs
                .bindings
                .hint(Cmd::Capture, "Capturar atajos del sistema")
        };
        controls = controls
            .push(small_button(
                "keyboard",
                &keyboard,
                LocalKeyboard,
                a.capture,
            ))
            .push(small_button(
                "lock",
                tr("Enviar Ctrl + Alt + Supr"),
                SendCad,
                false,
            ))
            .push(tip(
                btn(
                    container(
                        row![
                            icon("monitor", colors().link),
                            txt(
                                if t.profile.resolution.is_some() {
                                    format!("{} × {}", t.size[0], t.size[1])
                                } else {
                                    t.mode.label().to_owned()
                                },
                                12,
                                colors().link
                            )
                        ]
                        .align_y(Center)
                        .spacing(6),
                    )
                    .padding([0, 8])
                    .center_y(32),
                    Screen(display::Action::Open),
                    colors().raised,
                ),
                tr("Pantalla y resolución"),
            ))
            .push(small_button(
                if a.full { "back" } else { "full" },
                &if a.full {
                    a.prefs
                        .bindings
                        .hint(Cmd::Full, "Salir de pantalla completa")
                } else if a.capture {
                    tr("Pantalla completa").to_owned()
                } else {
                    a.prefs.bindings.hint(Cmd::Full, "Pantalla completa")
                },
                Full,
                a.full,
            ))
            .push(small_button(
                "more",
                tr("Controles de sesión"),
                Panel,
                a.panel,
            ));
    }
    container(controls)
        .height(BAR)
        .width(Fill)
        .padding([0, 8])
        .align_y(Center)
        .style(|_| surface(colors().panel))
        .into()
}
fn live_stats(t: &Tab, full: bool) -> String {
    let frame = t.link.frame.lock().unwrap_or_else(|e| e.into_inner());
    let (Some((fps, _)), Some((rx, tx))) = (frame.rates, frame.mbps) else {
        return "— FPS   ↓ — Mbps".into();
    };
    if full {
        let rtt = if frame.rtt == 0 {
            "—".into()
        } else {
            format!("{} ms", frame.rtt)
        };
        format!(
            "{fps:.0} FPS   ↓ {}  ↑ {}   RTT {rtt}",
            data_rate(rx),
            data_rate(tx)
        )
    } else {
        format!("{fps:.0} FPS  ↓ {}", data_rate(rx))
    }
}

fn footer(a: &App) -> El<'static> {
    let count = a.all_tabs().filter(|t| t.live()).count();
    let available = a.size.width - a.sidebar_width();
    let wide = available > 1160.;
    let mut data = row![
        dot(if count > 0 {
            colors().ok
        } else {
            colors().muted
        }),
        txt(
            if count == 1 {
                tr("1 sesión activa").to_string()
            } else {
                localized_format!("{count} sesiones activas", "{count} active sessions")
            },
            12,
            if count > 0 {
                colors().ok
            } else {
                colors().muted
            }
        )
    ]
    .spacing(10)
    .align_y(Center);
    if let Some(t) = a.active() {
        data = data.push(divider()).push(bold(
            short(&t.profile.name, if wide { 25 } else { 15 }),
            12,
            colors().text,
        ));
        if t.live() {
            if available > 875. {
                data = data.push(icon("monitor", colors().link)).push(txt(
                    format!("{} × {}", t.size[0], t.size[1]),
                    12,
                    colors().link,
                ));
            }
            if available > 1370. && !t.profile.username.is_empty() {
                data = data.push(txt(short(&t.profile.username, 22), 12, colors().muted));
            }
            if available > 660. {
                data = data.push(divider()).push(tip(
                    btn(
                        mono(live_stats(t, available > 970.), 12, colors().text),
                        Panel,
                        NONE,
                    )
                    .padding([2, 4]),
                    tr("FPS visibles · Descarga · Subida · Latencia (RTT)"),
                ));
            }
            let remote = a.desktop_focused();
            let (label, tone) = if let Some(warning) = t.link.clip.warning() {
                (tr(warning), colors().warn)
            } else if let Some(progress) = t.link.clip.progress() {
                (tr(progress), colors().link)
            } else if a.shell_unavailable() {
                (tr("Win local"), colors().warn)
            } else if remote && a.capture {
                (tr("Atajos remotos"), colors().link)
            } else if remote {
                (tr("Teclado normal"), colors().muted)
            } else {
                (tr("Teclado local"), colors().muted)
            };
            data = data
                .push(gap())
                .push(icon(
                    if t.link.clip.progress().is_some() {
                        "clip"
                    } else {
                        "keyboard"
                    },
                    tone,
                ))
                .push(txt(label, 12, tone));
        } else {
            data = data
                .push(txt(
                    if t.error.is_some() {
                        tr("Desconectado")
                    } else if t.cert.is_some() {
                        tr("Verificar certificado")
                    } else {
                        tr("Conectando…")
                    },
                    12,
                    status_color(t),
                ))
                .push(gap());
        }
        if wide || !t.live() {
            data = data
                .push(divider())
                .push(txt(t.profile.engine, 12, colors().muted))
                .push(icon("lock", colors().muted))
                .push(txt(
                    if t.profile.nla { "TLS + NLA" } else { "TLS" },
                    12,
                    colors().muted,
                ));
        }
    } else {
        data = data
            .push(gap())
            .push(txt(tr("Teclado local"), 12, colors().muted))
    }
    if a.all_tabs().count() > 1 {
        data = data.push(small_button(
            "power",
            tr("Desconectar todas las sesiones"),
            Work(Show(Dialog::CloseAll)),
            false,
        ))
    }
    container(data)
        .padding([0, 8])
        .width(Fill)
        .height(STATUS)
        .align_y(Center)
        .style(|_| surface(colors().side))
        .into()
}
fn desktop(a: &App, t: &Tab, preview: bool) -> El<'static> {
    screen::view(
        screen::Surface {
            frame: t.link.frame.clone(),
            size: t.size,
            id: t.id,
            cursor: a.cursor_for(t),
            #[cfg(feature = "test-desktop")]
            test_cursor: a.test.is_some(),
        },
        if preview && t.mode == Mode::Adaptive {
            Mode::Fit
        } else {
            t.mode
        },
        a.scale,
    )
}
impl App {
    // Only the label can start a drag. A drop can use the whole destination.
    pub fn tile_at(&self, point: iced::Point, header_only: bool) -> Option<u64> {
        let (id, r) = self
            .mosaic_regions()
            .into_iter()
            .find(|(_, r)| r.contains(point))?;
        if !header_only {
            return Some(id);
        }
        let width = r.width - 2. * TILE_INSET;
        let controls = 1 + usize::from(width > SHOW_DETACH) + usize::from(width > SHOW_CONTROLS);
        let padding = TILE_INSET + f32::from(TILE_PADDING);
        let end =
            r.x + r.width - padding - controls as f32 * (SMALL_BUTTON_WIDTH + TILE_ACTION_GAP);
        ((r.x + padding..end).contains(&point.x)
            && (r.y + TILE_INSET..r.y + TILE_INSET + TILE_BAR).contains(&point.y))
        .then_some(id)
    }
}

fn tile<'a>(a: &'a App, t: &'a Tab) -> El<'a> {
    let active = a.active == t.id;
    let drag = a.desk.mosaic.tile_drag.filter(|d| d.moving);
    let source = drag.is_some_and(|d| d.source == t.id);
    let target = drag.is_some_and(|d| d.target == Some(t.id));
    let color = if target {
        colors().link
    } else if active {
        colors().focus
    } else {
        colors().edge
    };
    iced::widget::responsive(move |size| {
        let width = size.width;
        let mut label = row![
            icon(
                "grip",
                if source {
                    colors().link
                } else {
                    colors().muted
                }
            ),
            dot(status_color(t)),
            bold(
                short(&t.profile.name, if width >= 420. { 20 } else { 12 }),
                12,
                colors().text
            )
            .wrapping(iced::widget::text::Wrapping::None)
        ]
        .align_y(Center)
        .spacing(6);
        if width > 745. || (!t.live() && width > 406.) {
            label = label.push(
                txt(
                    short(&t.profile.server, if width >= 480. { 26 } else { 17 }),
                    12,
                    colors().muted,
                )
                .wrapping(iced::widget::text::Wrapping::None),
            )
        }
        label = label.push(gap());
        let show_rates = t.live() && width > 435.;
        if show_rates {
            label = label.push(
                mono(live_stats(t, false), 11, colors().muted)
                    .wrapping(iced::widget::text::Wrapping::None),
            );
        }
        if width > 270. && (width > 555. || !show_rates) {
            label = label.push(
                container(bold(t.profile.engine, 10, colors().muted))
                    .padding([2, 5])
                    .style(|_| box_style(colors().bg, colors().edge)),
            )
        }
        let focus = tip(
            mouse_area(
                container(label)
                    .height(TILE_BAR)
                    .align_y(Center)
                    .width(Fill),
            )
            .interaction(mouse::Interaction::Grab),
            &format!(
                "{} · {}\n{}",
                t.profile.name,
                t.profile.server,
                tr("Arrastra para intercambiar posiciones. Haz clic para ampliar.")
            ),
        );
        let mut head = row![
            focus,
            small_button("expand", tr("Ampliar sesión"), Select(t.id), false)
        ]
        .align_y(Center)
        .spacing(TILE_ACTION_GAP);
        if width > SHOW_DETACH {
            head = head.push(small_button(
                "detach",
                tr("Separar en otra ventana"),
                Transfer(t.id),
                false,
            ));
        }
        if width > SHOW_CONTROLS {
            head = head.push(small_button(
                "more",
                tr("Controles de sesión"),
                Work(Controls(t.id)),
                false,
            ))
        }
        let title = container(head)
            .padding([0, TILE_PADDING])
            .height(TILE_BAR)
            .align_y(Center)
            .width(Fill)
            .style(move |_| {
                surface(if target {
                    colors().selected_hover
                } else if active || source {
                    colors().selected
                } else {
                    colors().panel
                })
                .border(Border::default().rounded(iced::border::top(6)))
            });
        let body: El = if t.live() {
            desktop(a, t, true)
        } else {
            let (msg, act) = if t.cert.is_some() {
                (tr("Verificar certificado"), Select(t.id))
            } else if t.error.is_some() {
                (tr("Revisar conexión"), Edit(t.id))
            } else {
                (tr("Conectando…"), Select(t.id))
            };
            container(btn(txt(msg, 13, colors().text), act, colors().raised).padding([8, 12]))
                .center_x(Fill)
                .center_y(Fill)
                .into()
        };
        let mut layers = stack![body];
        if target {
            let mut badge = row![icon("swap", colors().link)].align_y(Center).spacing(6);
            if width > 155. {
                badge = badge.push(bold(tr("Intercambiar"), 12, colors().text));
            }
            layers = layers.push(
                container(
                    container(badge)
                        .padding([6, 10])
                        .style(|_| box_style(colors().selected, colors().focus)),
                )
                .center_x(Fill)
                .center_y(Fill),
            );
        }
        container(column![title, layers])
            .width(Fill)
            .height(Fill)
            .padding(TILE_INSET)
            .style(move |_| {
                surface(colors().bg).border(Border {
                    width: if target || active { 2. } else { 1. },
                    color,
                    radius: 8.into(),
                })
            })
            .into()
    })
    .into()
}
fn mosaic(a: &App) -> El<'_> {
    use iced::widget::{PaneGrid, pane_grid as pg};
    let mosaic = &a.desk.mosaic;
    let Some(state) = &mosaic.grid else {
        return space().into();
    };
    let grid = PaneGrid::new(state, move |_, id, _| {
        let body = a
            .tabs
            .iter()
            .find(|t| t.id == *id)
            .map_or_else(|| space().into(), |t| tile(a, t));
        pg::Content::new(body)
    })
    .spacing(TILE_GAP)
    .min_size(mosaic.min_size(a.grid_size()))
    .on_resize(0, |e| Work(Split(e)))
    .style(|theme| pg::Style {
        hovered_split: pg::Line {
            color: colors().focus,
            width: 2.,
        },
        picked_split: pg::Line {
            color: colors().focus,
            width: 3.,
        },
        ..pg::default(theme)
    });
    let mut layers = stack![grid];
    if mosaic.tile_drag.is_some_and(|d| d.moving) {
        layers = layers.push(opaque(
            mouse_area(space().width(Fill).height(Fill)).interaction(mouse::Interaction::Grabbing),
        ));
    }
    container(layers)
        .padding(TILE_GAP)
        .height(Fill)
        .width(Fill)
        .style(|_| surface(colors().bg))
        .into()
}
fn catalog(a: &App) -> El<'_> {
    let hidden = a.sidebar_width() == 0.;
    let wide = a.size.width - a.sidebar_width() >= 900.;
    let entries = a.matching(a.desk.scope);
    let mut tools = quick(a).push(gap()).padding([4, 12]);
    if hidden && !a.saved.is_empty() {
        tools = tools
            .push(ib(
                "swap",
                tr("Importar / Exportar"),
                Work(Show(Dialog::Import)),
                colors().muted,
            ))
            .push(ib(
                "search",
                tr("Buscar equipos · Ctrl + K"),
                Search,
                colors().muted,
            ))
            .push(action(
                "plus",
                tr("Nueva conexión"),
                OpenNew,
                colors().text,
                colors().cta,
            ));
    }
    let mut page = column![
        container(tools)
            .width(Fill)
            .style(|_| surface(colors().side)),
        line()
    ];
    if !a.form_open
        && let Some((message, error)) = &a.feedback
    {
        page = page.push(
            container(txt(
                tr(message),
                13,
                if *error { colors().err } else { colors().ok },
            ))
            .padding([8, 16]),
        );
    }
    if a.saved.is_empty() {
        let empty = column![
            icon("monitor", colors().focus),
            bold(tr("Sin equipos guardados"), 16, colors().text),
            txt(
                tr("Crea una conexión o importa tus perfiles RDP."),
                13,
                colors().muted
            ),
            row![
                action(
                    "plus",
                    tr("Nueva conexión"),
                    OpenNew,
                    colors().text,
                    colors().cta
                ),
                action(
                    "upload",
                    tr("Importar"),
                    Work(Show(Dialog::Import)),
                    colors().link,
                    colors().raised
                ),
            ]
            .spacing(8)
        ]
        .align_x(Center)
        .spacing(12);
        return page
            .push(container(empty).center_x(Fill).center_y(Fill))
            .height(Fill)
            .into();
    }
    let scope = match a.desk.scope {
        Scope::All => tr("Equipos guardados"),
        Scope::Favorites => tr("Favoritos"),
        Scope::Recent => tr("Recientes"),
    };
    let mut title = row![
        bold(scope, 16, colors().text),
        txt(entries.len(), 13, colors().muted),
        gap()
    ]
    .spacing(8)
    .align_y(Center)
    .padding(iced::Padding::new(12.).left(18.));
    if !a.filter.is_empty() {
        title = title.push(action(
            "x",
            &short(&a.filter, 22),
            Filter(String::new()),
            colors().link,
            colors().selected,
        ));
    }
    title = title.push(ib(
        "refresh",
        if a.monitor.checking() {
            tr("Comprobando…")
        } else {
            tr("Comprobar estado")
        },
        CheckNow,
        colors().link,
    ));
    page = page.push(title);
    if entries.is_empty() {
        return page
            .push(
                container(txt(tr("No hay equipos que coincidan."), 13, colors().muted))
                    .padding([4, 18]),
            )
            .height(Fill)
            .into();
    }
    let mut header = row![
        pad(32.),
        bold(tr("Equipo"), 12, colors().muted).width(FillPortion(4)),
        bold(tr("Dirección"), 12, colors().muted).width(FillPortion(5))
    ]
    .spacing(10);
    if wide {
        header = header.push(bold(tr("Usuario"), 12, colors().muted).width(FillPortion(3)));
    }
    header = header
        .push(bold(tr("Motor"), 12, colors().muted).width(66))
        .push(bold(tr("Seguridad"), 12, colors().muted).width(68))
        .push(bold(tr("Estado"), 12, colors().muted).width(112))
        .push(pad(68.));
    let mut list = column![
        container(header)
            .padding([7, 4])
            .width(Fill)
            .style(|_| surface(colors().side))
    ];
    let single = iced::widget::text::Wrapping::None;
    let visible = Rows::new(a, List::Catalog, entries.len(), 37., a.size.height);
    list = Rows::pad(list, visible.before, 0.);
    for &i in &entries[visible.range] {
        let p = &a.saved[i];
        let (status, tone) = availability(a, p);
        let browse = Work(Browse(i));
        let action = profile_action(a, p);
        let mut info = row![
            bold(
                short(&p.name, if wide { 27 } else { 20 }),
                13,
                colors().text
            )
            .wrapping(single)
            .width(FillPortion(4)),
            mono(
                short(&p.server, if wide { 34 } else { 24 }),
                12,
                colors().muted
            )
            .wrapping(single)
            .width(FillPortion(5))
        ]
        .align_y(Center)
        .spacing(10);
        if wide {
            info = info.push(
                txt(
                    if p.username.is_empty() {
                        "—".into()
                    } else {
                        short(&p.username, 19)
                    },
                    13,
                    colors().muted,
                )
                .wrapping(single)
                .width(FillPortion(3)),
            );
        }
        info = info
            .push(txt(p.engine, 12, colors().muted).width(66))
            .push(txt(if p.nla { "NLA" } else { "TLS" }, 12, colors().muted).width(68))
            .push(
                row![dot(tone), txt(status, 12, tone)]
                    .spacing(6)
                    .align_y(Center)
                    .width(112),
            );
        let target = tip(
            btn(
                container(info).center_y(36).width(Fill),
                browse.clone(),
                NONE,
            )
            .width(Fill),
            &format!("{} · {} · {}", p.name, p.server, action),
        );
        let actions = row![
            ib("pen", tr("Editar perfil"), Open(i), colors().muted),
            ib("arrow", action, browse, colors().link)
        ]
        .spacing(4);
        let data = row![
            ib(
                "star",
                tr("Favorito"),
                Favorite(i),
                if p.favorite {
                    colors().warn
                } else {
                    colors().muted
                }
            ),
            target,
            actions
        ]
        .align_y(Center)
        .spacing(10)
        .padding([0, 4]);
        list = list.push(data).push(line());
    }
    list = Rows::pad(list, visible.after, 0.);
    page.push(
        scroller(container(list).padding(iced::Padding::ZERO.left(14).right(SCROLL_GUTTER)))
            .id("profile-catalog")
            .on_scroll(|v| Scrolled(List::Catalog, v.absolute_offset().y))
            .height(Fill),
    )
    .width(Fill)
    .height(Fill)
    .into()
}
fn fullscreen_exit(a: &App) -> El<'static> {
    let content = row![
        icon("back", colors().link),
        bold(tr("Salir de pantalla completa"), 13, colors().text),
        gap(),
        if a.prefs.bindings.label(Cmd::Full).len() <= 5 {
            keycap(&a.prefs.bindings.label(Cmd::Full))
        } else {
            icon("back", colors().muted)
        }
    ]
    .align_y(Center)
    .spacing(8);
    let exit = btn(
        container(content).padding([0, 12]).center_y(36),
        Full,
        colors().panel,
    )
    .width(workspace::EXIT_BUTTON_WIDTH);
    container(opaque(exit)).center_x(Fill).into()
}

pub(super) fn shell(a: &App) -> El<'_> {
    let mut content = Column::new().height(Fill).width(Fill);
    let immersive = a.full && a.active().is_some_and(Tab::live);
    if !immersive {
        content = content.push(header(a));
    }
    if let Some(t) = a.active() {
        if !immersive {
            content = content.push(tools(a, t))
        }
        let body = if a.tiled() {
            mosaic(a)
        } else if t.live() {
            desktop(a, t, false)
        } else {
            state(t)
        };
        let mut main = row![container(body).height(Fill).width(Fill)].height(Fill);
        if a.panel && t.live() {
            main = main.push(control(a, t))
        }
        if immersive
            && a.tools
            && !a.settings
            && !a.panel
            && (!a.local_input() || a.desk.tab_menu.is_some())
            && !a.switcher
            && a.confirm.is_none()
        {
            let controls = if a.prefs.reveal {
                opaque(column![header(a), tools(a, t)])
            } else {
                fullscreen_exit(a)
            };
            content = content.push(stack![main, controls])
        } else {
            content = content.push(main)
        }
    } else {
        content = content.push(catalog(a));
    }
    if !immersive {
        content = content.push(footer(a))
    }
    if a.sidebar_width() > 0. {
        return row![sidebar(a), content].height(Fill).into();
    }
    if a.desk.drawer && !immersive {
        let shade = mouse_area(
            container(space())
                .width(Fill)
                .height(Fill)
                .style(|_| surface(colors().scrim)),
        )
        .on_press(Work(Sidebar));
        return stack![content, opaque(shade), opaque(sidebar(a))].into();
    }
    content.into()
}
pub(super) fn dialog(a: &App, kind: Dialog) -> El<'_> {
    let (label, cta) = match kind {
        Dialog::Import | Dialog::Export | Dialog::Sync => return super::transfer::view(a, kind),
        Dialog::SaveSpace => (
            tr("Guardar espacio de trabajo"),
            if a.desk.mosaic.space.as_deref() == Some(a.desk.space_name.trim()) {
                tr("Actualizar")
            } else {
                tr("Guardar")
            },
        ),
        Dialog::DeleteSpace(_) => (tr("Eliminar espacio"), tr("Eliminar")),
        Dialog::MissingSpace(index) => {
            let name = a
                .desk
                .spaces
                .items
                .get(index)
                .map_or("", |s| s.name.as_str());
            return column![
                bold(tr("Revisa los perfiles del espacio"),18,colors().text),
                txt(name,14,colors().link),
                txt(tr("Falta un perfil o cambió el destino. Abre los equipos y guarda de nuevo la distribución."),14,colors().muted),
                row![gap(),action("check",tr("Cerrar"),Work(Cancel),Color::WHITE,colors().cta)]
            ].spacing(14).into();
        }
        Dialog::Folder => (tr("Nueva carpeta"), tr("Crear carpeta")),
        Dialog::CloseAll => (tr("Desconectar todas las sesiones"), tr("Desconectar")),
    };
    let mut body = column![bold(label, 20, colors().text)].spacing(16);
    match kind {
        Dialog::Import | Dialog::Export | Dialog::Sync | Dialog::MissingSpace(_) => unreachable!(),
        Dialog::SaveSpace => {
            let name = connections::input(tr("Nombre del espacio"), &a.desk.space_name, |s| {
                Work(Name(s))
            })
            .on_submit(Work(Submit))
            .id("space-name");
            body = body.push(name);
            if a.needs_profiles() {
                body = body.push(check(
                    tr("Guardar también las conexiones sin perfil"),
                    a.desk.include_profiles,
                    |v| Work(IncludeProfiles(v)),
                ));
            }
            let grid = &a.desk.mosaic;
            if let Some(shape) = grid.snapshot() {
                let mut labels = Column::new().spacing(5);
                for (i, id) in grid.ids.iter().enumerate() {
                    if let Some(t) = a.tabs.iter().find(|t| t.id == *id) {
                        labels = labels.push(
                            row![
                                mono(i + 1, 12, colors().muted),
                                txt(short(&t.profile.name, 24), 13, colors().text)
                            ]
                            .spacing(8)
                            .align_y(Center),
                        );
                    }
                }
                let focused = grid.ids.iter().position(|v| *v == a.active).unwrap_or(0);
                body = body.push(
                    row![
                        container(preview(&shape, focused, false))
                            .width(147)
                            .height(88),
                        container(scroller(labels)).max_height(100).width(Fill)
                    ]
                    .spacing(18)
                    .align_y(Center),
                );
            }
            body=body.push(txt(tr("El espacio guarda los perfiles, las proporciones y el panel activo. Las contraseñas se quedan en el almacén del sistema."),13,colors().muted));
        }
        Dialog::DeleteSpace(index) => {
            if let Some(saved) = a.desk.spaces.items.get(index) {
                body = body.push(bold(&saved.name, 15, colors().text));
            }
            body = body.push(txt(
                tr("Los perfiles y las conexiones abiertas se conservarán."),
                14,
                colors().muted,
            ));
        }
        Dialog::Folder => {
            let name = field(tr("Nombre de la carpeta"), &a.desk.folder, |v| {
                Work(Name(v))
            })
            .on_submit(Work(Submit))
            .id("new-folder");
            body = body.push(name);
        }
        Dialog::CloseAll => {
            let hint = tr(
                "Se cerrarán las conexiones RDP de todas las ventanas. El estado de cada escritorio dependerá de su servidor.",
            );
            body = body.push(txt(hint, 14, colors().muted))
        }
    }
    if let Some(s) = &a.desk.error {
        body = body.push(txt(tr(s), 13, colors().err))
    }
    let removing = matches!(kind, Dialog::DeleteSpace(_) | Dialog::CloseAll);
    body.push(
        row![
            gap(),
            action(
                "x",
                tr("Cancelar"),
                Work(Cancel),
                colors().text,
                colors().raised
            ),
            action(
                if matches!(kind, Dialog::DeleteSpace(_)) {
                    "trash"
                } else if kind == Dialog::CloseAll {
                    "power"
                } else {
                    "check"
                },
                cta,
                Work(Submit),
                if removing { colors().err } else { Color::WHITE },
                if removing {
                    colors().selected
                } else {
                    colors().cta
                }
            )
        ]
        .spacing(8),
    )
    .into()
}
