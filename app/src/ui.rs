use super::*;
use crate::bindings::{Command as Cmd, Edit as BindingEdit};
use Message::*;
use iced::{
    Alignment::Center,
    Border, Color, Fill, FillPortion, Font, Length, font,
    widget::{
        Button, Column, Row, Text, button, column, container, mouse_area, opaque, row, scrollable,
        space, stack, svg, text, text_input, tooltip,
    },
};

use workspace::List;
mod connections;
mod history_view;
mod palette;
mod resolution;
mod transfer;
mod updates_view;
mod workspace_view;
pub use palette::colors;
const NONE: Color = Color::TRANSPARENT;
pub const NORMAL: Font = if cfg!(windows) {
    Font::with_name("Segoe UI")
} else {
    Font::DEFAULT
};
const BOLD: Font = Font {
    weight: font::Weight::Semibold,
    ..NORMAL
};
const MONO: Font = Font::MONOSPACE;
const CONTROL_RADIUS: f32 = 6.;
const CONTROL_HEIGHT: f32 = 32.;
const ICON_GAP: f32 = 8.;
const DIALOG_RADIUS: f32 = 12.;
const TEXT_LINE: f32 = 20.;
const ICON_SIZE: f32 = 17.;
const SCROLL_WIDTH: f32 = 8.;
const SCROLL_GUTTER: f32 = SCROLL_WIDTH + 2. * ICON_GAP;

type El<'a> = Element<'a, Message>;
type Btn<'a> = Button<'a, Message>;

// Fixed-height rows preserve the scrollbar's full extent. Only build widgets
// for the viewport and a few extra rows for smooth wheel and keyboard moves.
struct Rows {
    range: std::ops::Range<usize>,
    before: f32,
    after: f32,
}
impl Rows {
    fn new(a: &App, list: List, total: usize, step: f32, height: f32) -> Self {
        let count = (height / step).ceil() as usize + 1;
        let offset = (a.desk.offsets[list as usize] / step) as usize;
        let first = offset.min(total.saturating_sub(count));
        let start = first.saturating_sub(4);
        let end = (first + count + 4).min(total);
        Self {
            range: start..end,
            before: start as f32 * step,
            after: (total - end) as f32 * step,
        }
    }
    fn pad<'a>(rows: Column<'a, Message>, height: f32, spacing: f32) -> Column<'a, Message> {
        if height > spacing {
            rows.push(v(height - spacing))
        } else {
            rows
        }
    }
}

// Keep the scroll thumb in the outer gutter, away from interactive rows.
fn scroller<'a>(content: impl Into<El<'a>>) -> scrollable::Scrollable<'a, Message> {
    let bar = scrollable::Scrollbar::new()
        .width(SCROLL_WIDTH)
        .scroller_width(SCROLL_WIDTH)
        .margin(ICON_GAP);
    scrollable(content)
        .direction(scrollable::Direction::Vertical(bar))
        .style(|theme, status| {
            let mut style = scrollable::default(theme, status);
            let active = matches!(
                status,
                scrollable::Status::Hovered {
                    is_vertical_scrollbar_hovered: true,
                    ..
                } | scrollable::Status::Dragged {
                    is_vertical_scrollbar_dragged: true,
                    ..
                }
            );
            let rail = &mut style.vertical_rail;
            rail.background = Some(colors().raised.into());
            rail.scroller.background = if active {
                colors().focus
            } else {
                colors().edge
            }
            .into();
            rail.border = iced::border::rounded(SCROLL_WIDTH / 2.);
            rail.scroller.border = rail.border;
            style
        })
}

pub(crate) fn short(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!(
            "{}…",
            s.chars().take(n.saturating_sub(1)).collect::<String>()
        )
    } else {
        s.to_owned()
    }
}
fn txt(s: impl ToString, sz: u16, c: Color) -> Text<'static> {
    text(s.to_string()).font(NORMAL).size(sz as f32).color(c)
}
fn bold(s: impl ToString, sz: u16, c: Color) -> Text<'static> {
    txt(s, sz, c).font(BOLD)
}
fn mono(s: impl ToString, sz: u16, c: Color) -> Text<'static> {
    txt(s, sz, c).font(MONO)
}
fn logo(size: f32) -> El<'static> {
    static LOGO: std::sync::OnceLock<svg::Handle> = std::sync::OnceLock::new();
    svg(LOGO
        .get_or_init(|| {
            svg::Handle::from_memory(
                include_bytes!(concat!(env!("OUT_DIR"), "/icon.svg")).as_slice(),
            )
        })
        .clone())
    .width(size)
    .height(size)
    .into()
}
fn icon(name: &str, c: Color) -> El<'static> {
    if name == "logo" {
        return logo(ICON_SIZE);
    }
    // Solid strokes stay visible at fractional DPI and on odd-sized controls.
    if matches!(name, "minus" | "plus" | "more") {
        let stroke = |w: f32, h: f32| {
            container(space())
                .width(w)
                .height(h)
                .style(move |_| surface(c).border(iced::border::rounded(2)))
        };
        let mark: El = match name {
            "plus" => stack![
                container(stroke(13., 2.)).center_x(16).center_y(16),
                container(stroke(2., 13.)).center_x(16).center_y(16)
            ]
            .into(),
            "more" => row![stroke(3., 3.), stroke(3., 3.), stroke(3., 3.)]
                .spacing(3)
                .into(),
            _ => stroke(12., 2.).into(),
        };
        return container(mark)
            .center_x(ICON_SIZE)
            .center_y(ICON_SIZE)
            .into();
    }
    let path = icons::path(name);
    thread_local! {
        static ICONS: std::cell::RefCell<std::collections::HashMap<&'static str, svg::Handle>> = Default::default();
    }
    let handle = ICONS.with(|icons| icons.borrow_mut().entry(path).or_insert_with(|| {
    let svg_data = format!(
        r#"<svg viewBox="0 0 24 24" width="24" height="24" xmlns="http://www.w3.org/2000/svg"><path d="{path}" fill="none" stroke="white" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
    );
    svg::Handle::from_memory(svg_data.into_bytes())
    }).clone());
    svg(handle)
        .width(ICON_SIZE)
        .height(ICON_SIZE)
        .style(move |_, _| svg::Style { color: Some(c) })
        .into()
}
fn pad(w: f32) -> El<'static> {
    space().width(w).into()
}
fn gap() -> El<'static> {
    space().width(Fill).into()
}
fn v(h: f32) -> El<'static> {
    space().height(h).into()
}
fn surface(c: Color) -> container::Style {
    container::Style::default().background(c)
}
fn box_style(bg: Color, line: Color) -> container::Style {
    surface(bg).border(Border {
        color: line,
        width: 1.,
        radius: CONTROL_RADIUS.into(),
    })
}
fn line() -> El<'static> {
    container(space())
        .height(1)
        .width(Fill)
        .style(|_| surface(colors().line))
        .into()
}
fn divider() -> El<'static> {
    container(space())
        .height(20)
        .width(1)
        .style(|_| surface(colors().line))
        .into()
}
fn dot(c: Color) -> El<'static> {
    container(space())
        .width(8)
        .height(8)
        .style(move |_| surface(c).border(iced::border::rounded(4)))
        .into()
}
fn btn<'a>(content: impl Into<El<'a>>, msg: Message, bg: Color) -> Btn<'a> {
    button(content)
        .padding(0)
        .on_press(msg)
        .style(move |_, state| {
            let fill = match state {
                button::Status::Hovered => {
                    if bg == colors().cta {
                        colors().accent_hover
                    } else if bg == colors().selected {
                        colors().selected_hover
                    } else if bg == colors().raised {
                        colors().line
                    } else {
                        colors().raised
                    }
                }
                button::Status::Pressed => {
                    if bg == colors().cta {
                        colors().accent_pressed
                    } else {
                        colors().selected
                    }
                }
                _ => bg,
            };
            button::Style {
                background: Some(fill.into()),
                border: iced::border::rounded(CONTROL_RADIUS),
                text_color: colors().text,
                ..Default::default()
            }
        })
}
fn tip(item: impl Into<El<'static>>, label: &str) -> El<'static> {
    tooltip(
        item,
        container(txt(label, 13, colors().text))
            .padding([8, 12])
            .style(|_| box_style(colors().panel, colors().line)),
        tooltip::Position::Bottom,
    )
    .gap(4)
    .delay(Duration::from_millis(420))
    .into()
}
fn ib(name: &str, label: &str, m: Message, c: Color) -> El<'static> {
    tip(
        btn(
            container(icon(name, c))
                .center_x(CONTROL_HEIGHT)
                .center_y(CONTROL_HEIGHT),
            m,
            NONE,
        ),
        label,
    )
}
fn action(name: &str, label: &str, m: Message, c: Color, bg: Color) -> Btn<'static> {
    let c = if bg == colors().cta { Color::WHITE } else { c };
    btn(
        container(
            row![icon(name, c), bold(label, 14, c)]
                .align_y(Center)
                .spacing(ICON_GAP),
        )
        .padding([0, 12])
        .center_y(CONTROL_HEIGHT),
        m,
        bg,
    )
}
fn preference<T: Copy + PartialEq>(
    label: &'static str,
    selected: T,
    choices: [(T, &'static str); 2],
    change: fn(T) -> Message,
) -> El<'static> {
    let mut options = Row::new().spacing(2);
    for (value, name) in choices {
        let active = selected == value;
        let mut item = Row::new().spacing(4).align_y(Center);
        if active {
            item = item.push(icon("check", colors().link));
        }
        item = item.push(bold(
            name,
            13,
            if active {
                colors().link
            } else {
                colors().muted
            },
        ));
        options = options.push(
            btn(
                container(item).center_x(Fill).center_y(29),
                change(value),
                if active { colors().selected } else { NONE },
            )
            .width(Fill),
        );
    }
    row![
        bold(label, 13, colors().text),
        gap(),
        container(options)
            .width(230)
            .padding(2)
            .style(|_| box_style(colors().side, colors().line))
    ]
    .align_y(Center)
    .into()
}

fn switch(on: bool, m: Message) -> El<'static> {
    const RADIUS: f32 = 12.;
    const INSET: f32 = 4.;
    const THUMB_RADIUS: f32 = RADIUS - INSET;
    let knob = container(space())
        .width(THUMB_RADIUS * 2.)
        .height(THUMB_RADIUS * 2.)
        .style(|_| surface(colors().bg).border(iced::border::rounded(THUMB_RADIUS)));
    let body = if on {
        row![gap(), knob]
    } else {
        row![knob, gap()]
    };
    let track = button(container(body).width(40).height(RADIUS * 2.).padding(INSET))
        .padding(0)
        .on_press(m.clone())
        .style(move |_, status| {
            let active = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let fill = match (on, active) {
                (true, true) => colors().focus,
                (true, false) => colors().cta,
                (false, true) => colors().muted,
                (false, false) => colors().edge,
            };
            button::Style {
                background: Some(fill.into()),
                border: iced::border::rounded(RADIUS),
                ..Default::default()
            }
        });
    mouse_area(container(track).center_y(CONTROL_HEIGHT))
        .on_press(m)
        .interaction(mouse::Interaction::Pointer)
        .into()
}
fn field<'a>(
    hint: &str,
    value: &str,
    msg: fn(String) -> Message,
) -> text_input::TextInput<'a, Message> {
    text_input(hint, value)
        .on_input(msg)
        .on_submit(Connect)
        .size(15)
        .line_height(iced::widget::text::LineHeight::Absolute(iced::Pixels(
            TEXT_LINE,
        )))
        .padding(12)
        .style(|_, status| {
            let edge = match status {
                text_input::Status::Focused { .. } => colors().focus,
                text_input::Status::Hovered => colors().muted,
                _ => colors().edge,
            };
            text_input::Style {
                background: colors().panel.into(),
                border: Border {
                    width: if matches!(status, text_input::Status::Focused { .. }) {
                        2.
                    } else {
                        1.
                    },
                    color: edge,
                    radius: CONTROL_RADIUS.into(),
                },
                icon: colors().muted,
                placeholder: colors().muted,
                value: colors().text,
                selection: colors().selection,
            }
        })
}
fn keycap(s: &str) -> El<'static> {
    container(mono(s, 12, colors().muted))
        .padding([4, 8])
        .style(|_| box_style(colors().raised, colors().raised))
        .into()
}

fn check(
    label: &'static str,
    checked: bool,
    on_toggle: impl Fn(bool) -> Message + 'static,
) -> El<'static> {
    iced::widget::checkbox(checked)
        .label(label)
        .size(15)
        .text_size(13)
        .spacing(8)
        .font(NORMAL)
        .on_toggle(on_toggle)
        .style(move |_, status| {
            let hovered = matches!(status, iced::widget::checkbox::Status::Hovered { .. });
            iced::widget::checkbox::Style {
                background: if checked {
                    colors().cta
                } else {
                    colors().panel
                }
                .into(),
                icon_color: Color::WHITE,
                border: iced::border::rounded(4)
                    .width(1)
                    .color(if hovered || checked {
                        colors().focus
                    } else {
                        colors().muted
                    }),
                text_color: Some(if hovered {
                    colors().link
                } else {
                    colors().text
                }),
            }
        })
        .into()
}
fn availability(a: &App, p: &Profile) -> (&'static str, Color) {
    use crate::availability::Status::*;
    match a.status(p) {
        Live => (tr("En sesión"), colors().ok),
        Connecting => (tr("Conectando"), colors().warn),
        Certificate => (tr("Verificar"), colors().warn),
        Interrupted => (tr("Interrumpida"), colors().err),
        Unknown => (tr("Sin comprobar"), colors().muted),
        Checking => (tr("Comprobando…"), colors().link),
        Available => (tr("Puerto abierto"), colors().ok),
        Refused => (tr("Puerto cerrado"), colors().warn),
        NoResponse => (tr("Sin respuesta"), colors().err),
        Unresolved => (tr("Sin resolver"), colors().warn),
    }
}

fn data_size(bytes: f64) -> String {
    if bytes < 1024. {
        format!("{bytes:.0} B")
    } else if bytes < 1048576. {
        format!("{:.1} KiB", bytes / 1024.)
    } else {
        format!("{:.2} MiB", bytes / 1048576.)
    }
}

fn data_rate(mbps: f64) -> String {
    match mbps {
        0. => "0 bps".into(),
        n if n < 0.001 => format!("{:.0} bps", n * 1_000_000.),
        n if n < 1. => format!("{:.1} kbps", n * 1000.),
        n => format!("{n:.2} Mbps"),
    }
}

fn diagnostics(t: &Tab) -> El<'static> {
    let frame = t.link.frame.lock().unwrap_or_else(|e| e.into_inner());
    let value = |label: &str, v: String| {
        row![
            txt(tr(label), 13, colors().muted),
            gap(),
            mono(v, 13, colors().text)
        ]
        .align_y(Center)
    };
    let speed = |rate: Option<f64>| rate.map_or("—".into(), data_rate);
    let mut rows = column![
        value("Descarga", speed(frame.mbps.map(|(rx, _)| rx))),
        value("Subida", speed(frame.mbps.map(|(_, tx)| tx))),
        value(
            "Latencia (RTT)",
            if frame.rtt == 0 {
                "—".into()
            } else {
                format!("{} ms", frame.rtt)
            }
        ),
        value(
            "Actualizaciones visibles",
            frame
                .rates
                .map_or("—".into(), |(fps, _)| format!("{fps:.1} FPS"))
        ),
        value(
            "Imagen decodificada",
            frame
                .rates
                .map_or("—".into(), |(_, n)| format!("{}/s", data_size(n)))
        ),
    ]
    .spacing(10);
    if t.profile.limits.preset == crate::limits::Preset::Adaptive {
        rows = rows.push(value(
            "Límite automático",
            format!("{} FPS", frame.target_fps()),
        ));
        if let Some(reason) = frame.tuner.reason()
            && frame.target_fps() > t.profile.limits.background
        {
            rows = rows.push(value("Motivo del ajuste", tr(reason).into()));
        }
    }
    if let Some(audio) = t.link.audio.signal() {
        rows = rows
            .push(value(
                "Formato de audio",
                format!("{} · {} Hz × {}", audio.codec, audio.rate, audio.channels),
            ))
            .push(value("Datos de audio", data_size(audio.bytes as f64)));
    }
    if let Some((rx, tx)) = frame.traffic {
        rows = rows
            .push(value("Recibido", data_size(rx as f64)))
            .push(value("Enviado", data_size(tx as f64)));
        if frame.gfx > 0 {
            let video = frame.video.totals;
            rows = rows.push(value("Gráficos", video.label().into()));
            for (label, bytes) in [
                ("Datos H.264", video.avc_bytes),
                ("Datos progresivos", video.progressive_bytes),
                ("Datos planares", video.planar_bytes),
            ] {
                if bytes > 0 {
                    rows = rows.push(value(label, data_size(bytes as f64)));
                }
            }
            if video.pictures() > 0 {
                rows = rows
                    .push(value("Imágenes H.264", video.pictures().to_string()))
                    .push(value(
                        "Decodificación H.264",
                        frame
                            .video
                            .decode_ms
                            .map_or_else(|| "—".into(), |v| format!("{v:.2} ms")),
                    ));
            }
            if video.errors > 0 {
                rows = rows.push(value("Fallos de H.264", video.errors.to_string()));
            }
        }
    }
    rows.into()
}

fn control(a: &App, t: &Tab) -> El<'static> {
    let name = short(&t.profile.name, 19);
    let id = t.id;
    let microphone = if !t.profile.microphone {
        "Micrófono desactivado"
    } else if t
        .link
        .frame
        .lock()
        .is_ok_and(|frame| frame.microphone_failed)
    {
        "No se pudo abrir el micrófono local."
    } else {
        "Micrófono compartido hasta desconectar."
    };
    let content = column![
        row![
            bold(tr("Controles de sesión"), 20, colors().text),
            gap(),
            ib("x", tr("Cerrar controles"), Panel, colors().muted)
        ]
        .align_y(Center),
        row![
            icon("monitor", colors().focus),
            bold(&name, 14, colors().text),
            txt("RDP", 11, colors().muted)
        ]
        .spacing(ICON_GAP)
        .align_y(Center),
        line(),
        row![
            bold(tr("Diagnóstico"),16,colors().text),
            gap(),
            txt(tr("En tiempo real"),12,colors().muted)
        ].align_y(Center),
        diagnostics(t),
        line(),
        row![bold(tr("Capturas"),16,colors().text),gap(),ib("folder",tr("Abrir carpeta de capturas"),Media(id,capture::Action::Folder),colors().muted)].align_y(Center),
        row![
            action("camera",tr("Imagen"),Media(id,capture::Action::Snapshot),colors().text,colors().raised),
            action("record", t.capture.label(),Media(id,capture::Action::Toggle),if t.capture.active(){colors().err}else{colors().text},colors().raised)
        ].spacing(6).align_y(Center),
        match &t.capture.status{
            Some(Ok(path))=>tip(txt(path.file_name().unwrap_or_default().to_string_lossy().to_string(),12,colors().ok), &path.display().to_string()),
            Some(Err(msg))=>txt(tr(msg),12,colors().warn).into(),
            None=>txt(tr(if t.capture.active(){"Grabando esta sesión · Sin audio"}else{"Solo esta sesión · PNG o AVI sin audio"}),12,colors().muted).into()
        },
        line(),
        bold(tr("Límites de esta sesión"),16,colors().text),
        connections::limits(t.profile.limits,move |v|SessionLimits(id,v),true),
        txt(tr("Para conservar los cambios, edita el perfil."),13,colors().muted),
        line(),
        row![
            icon("audio",colors().muted),
            bold(tr("Audio remoto"),14,colors().text),
            gap(),
            container(connections::playback(t.profile.audio,move |mode|SessionAudio(id,mode))).width(134)
        ].spacing(8).align_y(Center),
        txt(tr(if t.link.audio.enabled() && t.link.audio.failed() {
            "No se pudo abrir la salida de audio. Reintentando…"
        } else {match t.profile.audio {
            audio::Playback::Focused=>"Solo se oye la sesión enfocada.",
            audio::Playback::Always=>"Se oye también en segundo plano.",
            audio::Playback::Muted=>"La reproducción está silenciada.",
        }}),13,if t.link.audio.enabled() && t.link.audio.failed(){colors().warn}else{colors().muted}),
        txt(tr(microphone),13,if t.profile.microphone {colors().warn} else {colors().muted}),
        line(),
        bold(tr("Teclado"), 16, colors().text),
        row![
            icon("keyboard", colors().focus),
            bold(tr("Capturar atajos del sistema"), 14, colors().text),
            gap(),
            switch(a.capture, LocalKeyboard)
        ]
        .align_y(Center)
        .spacing(ICON_GAP),
        txt(
            if a.shell_unavailable() {
                tr("No se pudieron capturar los atajos de Windows. La escritura normal sigue disponible.")
            } else if a.capture {
                tr("Los atajos van a la sesión activa. Ctrl + Alt + Intro permite salir de pantalla completa.")
            } else {
                tr("Escribe en la sesión activa. Win y Alt + Tab se quedan en tu equipo.")
            },
            14,
            colors().muted
        ),
        row![
            txt(tr("Alternar"), 14, colors().muted),
            gap(),
            keycap(&a.prefs.bindings.label(Cmd::Capture))
        ]
        .spacing(4)
        .align_y(Center),
        btn(
            row![
                icon("keyboard", colors().muted),
                bold(tr("Enviar Ctrl + Alt + Supr"), 14, colors().text),
                gap(),
                icon("rt", colors().muted)
            ]
            .align_y(Center)
            .spacing(ICON_GAP),
            SendCad,
            NONE
        )
        .padding([8, 0]),
        line(),
        bold(tr("Portapapeles de esta sesión"), 16, colors().text),
        connections::clipboard(t.profile.clipboard, move |mode| SessionClipboard(id, mode)),
        if t.profile.clipboard!=paste::Direction::Off && t.link.clip.ready() {
            El::from(txt(tr(if t.link.clip.files_enabled() {"Texto, imágenes y archivos"} else {"Texto e imágenes. El servidor no admite archivos."}),13,colors().muted))
        }else{El::from(space().height(0))},
        if t.profile.clipboard == paste::Direction::Off {
            El::from(txt(tr("El portapapeles se queda en cada equipo."), 13, colors().muted))
        } else if !t.link.clip.ready() {
            El::from(txt(tr("El servidor no ha habilitado el portapapeles RDP."), 13, colors().muted))
        } else if t.profile.clipboard.sends() {
            btn(row![
                icon("keyboard", colors().muted), bold(tr("Pegar del anfitrión"), 14, colors().text), gap(), keycap("Ctrl"), keycap("V")
            ].align_y(Center).spacing(6), PasteHost, NONE).padding([8,0]).into()
        } else {
            El::from(txt(tr("Solo la sesión enfocada puede enviar contenido al anfitrión."), 13, colors().muted))
        },
        line(),
        bold(tr("Ventana"), 16, colors().text),
        btn(
            row![
                icon("full", colors().muted),
                bold(
                    if a.full {
                        tr("Salir de pantalla completa")
                    } else {
                        tr("Pantalla completa")
                    },
                    14,
                    colors().text
                ),
                gap(),
                if a.capture && !a.full { icon("rt", colors().muted) } else { keycap(&a.prefs.bindings.label(Cmd::Full)) }
            ]
            .align_y(Center)
            .spacing(ICON_GAP),
            Full,
            NONE
        )
        .padding([8, 0]),
        btn(
            row![
                icon("monitor", colors().muted),
                bold(tr("Resolución"), 14, colors().text),
                gap(),
                bold(t.mode.label(), 14, colors().focus),
                icon("rt", colors().muted)
            ]
            .spacing(ICON_GAP)
            .align_y(Center),
            Settings,
            NONE
        )
        .padding([8, 0]),
        line(),
        bold(tr("Conexión"), 16, colors().text),
        row![
            txt(tr("Motor RDP"), 14, colors().muted),
            gap(),
            bold(t.profile.engine, 14, colors().text)
        ],
        row![
            txt(tr("Resolución remota"), 14, colors().muted),
            gap(),
            mono(format!("{} × {}", t.size[0], t.size[1]), 13, colors().text)
        ],
        row![
            txt(tr("Seguridad solicitada"), 14, colors().muted),
            gap(),
            bold(if t.profile.nla { "NLA" } else { "TLS" }, 14, colors().text)
        ],
        line(),
        if a.detached {
            action("attach", tr("Reintegrar en la ventana principal"), Transfer(t.id), colors().link, NONE)
        } else {
            action("plus", tr("Abrir con otro motor"), Edit(t.id), colors().link, NONE)
        }
    ]
    .spacing(16);
    let close = btn(
        container(
            row![
                icon("power", colors().err),
                bold(
                    localized_format!("Desconectar {}", "Disconnect {}", short(&name, 16)),
                    14,
                    colors().err
                )
            ]
            .spacing(ICON_GAP)
            .align_y(Center),
        )
        .center_x(Fill)
        .center_y(40)
        .style(|_| box_style(NONE, colors().edge)),
        Disconnect(t.id),
        NONE,
    );
    let inset = iced::Padding::ZERO.right(SCROLL_GUTTER);
    let contents = scroller(container(content).padding(inset))
        .id("session-controls")
        .height(Fill);
    container(column![contents, container(close).padding(inset)].spacing(16))
        .width(workspace::CONTROL_PANEL)
        .height(Fill)
        .padding(iced::Padding::new(24.).right(0.))
        .style(|_| surface(colors().panel))
        .into()
}

fn state(t: &Tab) -> El<'_> {
    let content = if let Some(cert) = &t.cert {
        let id = t.id;
        let changed = cert.previous.is_some();
        let fingerprint = |value: &str, heading: &str| {
            let (first, last) =
                value.split_at(value.char_indices().nth(48).map_or(value.len(), |(i, _)| i));
            container(
                column![
                    bold(heading, 13, colors().muted),
                    mono(first, 14, colors().text),
                    mono(last, 14, colors().text)
                ]
                .spacing(4),
            )
            .width(Fill)
            .padding([10, 14])
            .style(|_| box_style(colors().panel, colors().line))
        };
        let mut prompt = column![
            row![icon("lock", if changed { colors().err } else { colors().warn }),
                bold(if changed { tr("El certificado cambió") } else { tr("Verificar certificado") }, 23, colors().text)
            ].align_y(Center).spacing(10),
            mono(t.profile.certificate_name(cert.gateway).unwrap_or_default(), 15, colors().link),
            txt(if changed {
                tr("La huella es distinta de la guardada. Cancela si no puedes confirmar el cambio con el administrador.")
            } else {
                tr("Compara la huella SHA-256 con la del equipo antes de aceptar.")
            }, 14, if changed { colors().warn } else { colors().muted }),
        ].spacing(12);
        if let Some(previous) = &cert.previous {
            prompt = prompt.push(fingerprint(previous, tr("Huella anterior")));
        }
        prompt = prompt
            .push(fingerprint(
                &cert.fingerprint,
                tr("Huella recibida · SHA-256"),
            ))
            .push(check(
                if changed {
                    tr("Reemplazar la huella guardada para este equipo y puerto")
                } else {
                    tr("Recordar este certificado para este equipo y puerto")
                },
                cert.remember,
                move |checked| RememberCertificate(id, checked),
            ));
        if let Some(error) = cert.error {
            prompt = prompt.push(txt(tr(error), 13, colors().err));
        }
        prompt = prompt.push(
            row![
                gap(),
                action(
                    "x",
                    tr("Cancelar"),
                    Trust(id, false),
                    colors().text,
                    colors().raised
                ),
                action(
                    "check",
                    if cert.remember {
                        tr("Aceptar y recordar")
                    } else {
                        tr("Aceptar una vez")
                    },
                    Trust(id, true),
                    Color::WHITE,
                    colors().cta
                )
            ]
            .spacing(10),
        );
        return container(scroller(
            container(container(prompt).padding(16).max_width(544)).center_x(Fill),
        ))
        .center_x(Fill)
        .center_y(Fill)
        .into();
    } else if let Some(error) = &t.error {
        column![
            icon("monitor", colors().err),
            bold(tr("Sesión interrumpida"), 26, colors().text),
            txt(locale::failure(error), 15, colors().muted),
            row![
                action(
                    "x",
                    tr("Cerrar"),
                    Disconnect(t.id),
                    colors().text,
                    colors().raised
                ),
                action(
                    "refresh",
                    tr("Revisar conexión"),
                    Edit(t.id),
                    Color::WHITE,
                    colors().cta
                )
            ]
            .spacing(12)
        ]
    } else {
        column![
            icon("monitor", colors().focus),
            bold(
                match t.link.frame.lock().map_or(0, |f| f.retry) {
                    0 => localized_format!("Conectando a {}", "Connecting to {}", t.profile.name),
                    n => localized_format!("Reconectando · {}/3", "Reconnecting · {}/3", n),
                },
                24,
                colors().text
            ),
            txt(
                format!("{}  ·  {}", t.profile.server, t.profile.engine),
                15,
                colors().muted
            ),
            action(
                "x",
                tr("Cancelar"),
                Disconnect(t.id),
                colors().text,
                colors().raised
            )
        ]
    };
    container(content.spacing(20).max_width(520))
        .center_x(Fill)
        .center_y(Fill)
        .into()
}
fn overlay<'a>(body: El<'a>, content: El<'a>, dismiss: Message) -> El<'a> {
    modal(body, container(content).padding(24).into(), dismiss, 440.)
}
fn modal<'a>(body: El<'a>, content: El<'a>, dismiss: Message, width: f32) -> El<'a> {
    let dark = mouse_area(
        container(space())
            .width(Fill)
            .height(Fill)
            .style(|_| surface(colors().scrim)),
    )
    .on_press(dismiss);
    let dialog = container(opaque(container(content).width(width).style(|_| {
        surface(colors().panel).border(Border {
            color: colors().edge,
            width: 1.,
            radius: DIALOG_RADIUS.into(),
        })
    })))
    .center_x(Fill)
    .center_y(Fill);
    stack![body, opaque(dark), dialog].into()
}
fn keyboard_settings<'a>(body: El<'a>, a: &App) -> El<'a> {
    use BindingEdit::*;
    let state = a.binding_editor;
    let title = row![
        ib("left", tr("Volver"), Binding(Closed), colors().text),
        bold(tr("Teclado y atajos"), 16, colors().text),
        gap(),
        ib("x", tr("Cerrar"), Settings, colors().muted)
    ]
    .spacing(8)
    .align_y(Center)
    .padding(8);
    let mut rows = column![txt(
        tr("Elige un atajo y pulsa la nueva combinación. Esc cancela."),
        13,
        colors().muted
    )]
    .spacing(5);
    if state == Conflict {
        rows=rows.push(txt(tr("Atajo reservado o en uso. Prueba otra combinación con Ctrl, Alt o una tecla de función."),13,colors().warn));
    }
    for cmd in bindings::COMMANDS {
        let active = state == Listen(cmd);
        let label = if active {
            tr("Pulsa las teclas…").to_owned()
        } else {
            a.prefs.bindings.label(cmd)
        };
        rows = rows.push(
            btn(
                row![txt(cmd.label(), 13, colors().text), gap(), keycap(&label)].align_y(Center),
                Binding(Listen(cmd)),
                if active { colors().selected } else { NONE },
            )
            .padding([4, 8])
            .width(Fill),
        );
    }
    rows = rows
        .push(line())
        .push(bold(tr("Teclas enviadas a la sesión"), 14, colors().text));
    for (&from, &to) in &a.prefs.bindings.remap {
        rows = rows.push(
            row![
                keycap(keys::name(from)),
                txt("→", 14, colors().muted),
                keycap(keys::name(to)),
                gap(),
                ib("x", tr("Quitar"), Binding(Remove(from)), colors().muted)
            ]
            .align_y(Center)
            .spacing(8),
        );
    }
    let prompt = match state {
        Source => tr("Pulsa la tecla de origen…").to_owned(),
        Destination(from) => localized_format!(
            "{} → Pulsa la tecla de destino…",
            "{} → Press the destination key…",
            keys::name(from)
        ),
        _ => tr("Añadir asignación").to_owned(),
    };
    rows = rows
        .push(action(
            "plus",
            &prompt,
            Binding(Source),
            colors().link,
            NONE,
        ))
        .push(txt(
            tr("Ctrl + Alt + Intro siempre permite salir de pantalla completa."),
            13,
            colors().muted,
        ))
        .push(action(
            "refresh",
            tr("Restaurar valores originales"),
            Binding(Reset),
            colors().muted,
            NONE,
        ));
    if a.prefs_error {
        rows = rows.push(txt(
            tr("No se pudo guardar la configuración."),
            13,
            colors().err,
        ))
    }
    let list = container(scroller(
        rows.padding(iced::Padding::new(14.).left(18.).right(SCROLL_GUTTER)),
    ))
    .max_height((a.size.height - 92.).max(80.));
    modal(body, column![title, line(), list].into(), Settings, 480.)
}

fn commands_menu<'a>(a: &App, menu: &crate::commands::Menu, body: El<'a>) -> El<'a> {
    use crate::commands::Action as A;
    let search = row![
        icon("command", colors().link),
        field(
            tr("Buscar comandos, sesiones y perfiles…"),
            &menu.query,
            |s| Commands(A::Filter(s))
        )
        .id("commands-query")
        .on_submit_maybe(None)
        .size(14)
        .padding(8),
        btn(keycap("Esc"), Commands(A::Close), NONE)
    ]
    .align_y(Center)
    .spacing(10)
    .padding(12);
    let mut list = Column::new().width(Fill).padding(6);
    for (i, item) in menu.items.iter().enumerate() {
        let selected = i == menu.selected;
        let face = row![
            icon(
                item.icon,
                if selected {
                    colors().link
                } else {
                    colors().muted
                }
            ),
            bold(short(&item.label, 34), 13, colors().text),
            gap(),
            txt(short(&item.detail, 24), 12, colors().muted),
        ]
        .align_y(Center)
        .spacing(9);
        list = list.push(
            btn(
                container(face)
                    .width(Fill)
                    .height(38)
                    .align_y(Center)
                    .padding([0, 10]),
                Commands(A::Run(Some(i))),
                if selected { colors().selected } else { NONE },
            )
            .width(Fill),
        );
    }
    if menu.items.is_empty() {
        list = list.push(
            container(txt(tr("Sin coincidencias"), 13, colors().muted))
                .center_x(Fill)
                .center_y(70),
        );
    }
    let results = container(scroller(list).id("commands-results"))
        .max_height((a.size.height - 200.).clamp(90., 352.));
    let footer = row![
        txt(tr("Paleta de comandos"), 12, colors().muted),
        gap(),
        keycap("Enter"),
        txt(tr("Ejecutar"), 12, colors().muted)
    ]
    .align_y(Center)
    .spacing(8)
    .padding([8, 16]);
    modal(
        body,
        column![search, line(), results, line(), footer].into(),
        Commands(A::Close),
        520.,
    )
}

pub fn view(a: &App) -> El<'_> {
    let body = workspace_view::shell(a);
    if let Some(view) = &a.history.panel {
        return history_view::show(a, view, body);
    }
    if let Some(menu) = &a.desk.commands {
        return commands_menu(a, menu, body);
    }
    if let Some(editor) = &a.desk.screen
        && let Some(t) = a.active()
    {
        return resolution::popup(a, t, editor, body);
    }
    if let Some(menu) = &a.desk.tab_menu {
        return workspace_view::tab_menu(a, menu, body);
    }
    if let Some(dialog) = a.desk.dialog {
        let content = workspace_view::dialog(a, dialog);
        if matches!(
            dialog,
            workspace::Dialog::Import | workspace::Dialog::Export | workspace::Dialog::Sync
        ) {
            return modal(body, content, Work(Action::Cancel), 510.);
        }
        return overlay(body, content, Work(Action::Cancel));
    }
    if a.form_open && a.confirm.is_none() {
        return modal(body, connections::form(a), HideForm, 528.);
    }
    if a.account_busy && a.confirm.is_none() {
        let status = container(bold(
            localized_format!(
                "Conectando a {}…",
                "Connecting to {}…",
                short(&a.form.name, 30)
            ),
            13,
            colors().text,
        ))
        .padding([10, 16])
        .style(|_| {
            surface(colors().panel).border(Border {
                color: colors().edge,
                width: 1.,
                radius: DIALOG_RADIUS.into(),
            })
        });
        return stack![
            body,
            opaque(container(status).center_x(Fill).center_y(Fill))
        ]
        .into();
    }
    if a.settings {
        if a.updates.open {
            return updates_view::dialog(body, a);
        }
        if a.binding_editor != BindingEdit::Closed {
            return keyboard_settings(body, a);
        }
        let tab = a.active().filter(|t| t.live());
        let mode = tab.map_or(a.prefs.mode, |t| t.mode);
        let mut choices = Column::new().spacing(2);
        for option in Mode::ALL {
            let selected = mode == option;
            let help = match option {
                Mode::Adaptive if a.tiled() => tr("Adaptar al tamaño del panel"),
                Mode::Adaptive => tr("Cambiar la resolución remota"),
                Mode::Fit => tr("Mantener las proporciones"),
                Mode::Native => tr("Un píxel por píxel"),
                Mode::Stretch => tr("Ocupar toda la ventana"),
            };
            let c = if selected {
                colors().focus
            } else {
                colors().muted
            };
            choices = choices.push(
                btn(
                    row![
                        icon(if selected { "check" } else { "monitor" }, c),
                        bold(option.label(), 13, colors().text),
                        gap(),
                        txt(help, 13, c)
                    ]
                    .align_y(Center)
                    .spacing(8),
                    ChangeMode(option),
                    if selected { colors().selected } else { NONE },
                )
                .padding([8, 8])
                .width(Fill),
            );
        }
        let heading = row![
            icon("gear", colors().focus),
            pad(9.),
            bold(tr("Configuración"), 16, colors().text),
            gap(),
            ib("x", tr("Cerrar · Esc"), Settings, colors().muted)
        ]
        .align_y(Center)
        .padding(iced::Padding::new(8.).left(18.).right(10.));
        let mut options = column![
            preference(
                tr("Idioma"),
                a.prefs.language,
                [(Language::Es, "Español"), (Language::En, "English")],
                SetLanguage
            ),
            preference(
                tr("Tema"),
                a.prefs.appearance,
                [
                    (Appearance::Dark, tr("Oscuro")),
                    (Appearance::Light, tr("Claro"))
                ],
                SetAppearance
            ),
            action(
                "keyboard",
                tr("Teclado y atajos"),
                Binding(BindingEdit::List),
                colors().link,
                colors().raised
            )
            .width(Fill),
            line(),
            bold(
                tab.map_or_else(
                    || tr("Resolución para nuevas conexiones").into(),
                    |t| format!(
                        "{} · {} × {}",
                        short(&t.profile.name, 25),
                        t.size[0],
                        t.size[1]
                    )
                ),
                14,
                colors().text
            ),
            choices
        ]
        .spacing(8);
        if let Some(t) = tab
            && mode == Mode::Adaptive
        {
            options = options.push(txt(t.resize_status(), 13, colors().muted));
        } else if let Some(t) = tab
            && let Some(r) = t.profile.resolution
        {
            let (w, h) = (r.width, r.height);
            let [rw, rh] = t.size;
            let info = if [w as u32, h as u32] == t.size {
                localized_format!(
                    "Resolución fija · {w} × {h}",
                    "Fixed resolution · {w} × {h}"
                )
            } else {
                localized_format!(
                    "Solicitada · {w} × {h}   Remota · {rw} × {rh}",
                    "Requested · {w} × {h}   Remote · {rw} × {rh}"
                )
            };
            options = options.push(txt(info, 13, colors().muted));
        }
        if tab.is_some() {
            options = options.push(
                action(
                    "monitor",
                    tr("Cambiar resolución"),
                    Screen(display::Action::Open),
                    colors().link,
                    colors().raised,
                )
                .width(Fill),
            );
        }
        options = options
            .push(line())
            .push(
                row![
                    bold(
                        tr("Mostrar barras al acercar el ratón al borde superior"),
                        13,
                        colors().text
                    )
                    .width(Fill),
                    switch(a.prefs.reveal, ToggleBar)
                ]
                .spacing(12)
                .align_y(Center),
            )
            .push(row![
                bold(tr("Permitir que el servidor oculte el cursor"), 13, colors().text).width(Fill),
                switch(a.prefs.allow_cursor_hide, ToggleCursorHide)
            ].align_y(Center).spacing(12))
            .push(line())
            .push(bold(tr("Nuevas sesiones"),13,colors().muted))
            .push(row![bold(tr("Restaurar pestañas y ventanas al iniciar"),13,colors().text).width(Fill),switch(a.prefs.restore_windows,RestorePref)].align_y(Center))
            .push(txt(tr("Vuelve a abrir los perfiles y el mosaico anteriores. Las conexiones temporales esperan tu confirmación."), 13, colors().muted))
            .push(row![bold(tr("Reconectar si se pierde la red"),13,colors().text).width(Fill),switch(!a.prefs.disable_reconnect,ReconnectPref)].align_y(Center))
            .push(row![bold(tr("Usar RDPGFX y H.264 si están disponibles"),13,colors().text).width(Fill),switch(!a.prefs.classic_graphics,GraphicsPref)].align_y(Center))
            .push(line())
            .push(row![
                 bold(tr("Comprobar equipos cada minuto"), 13, colors().text).width(Fill),
                 switch(a.prefs.auto_check, AutoCheck)
            ].align_y(Center).spacing(12))
            .push(txt(tr("Prueba el puerto TCP de los perfiles guardados sin iniciar sesión. Si no responde, el equipo podría estar fuera de la red."), 13, colors().muted))
            ;
        if !a.detached {
            options = options.push(line()).push(
                btn(
                    row![
                        icon("refresh", colors().link),
                        bold(tr("Actualizaciones"), 13, colors().text),
                        gap(),
                        txt(format!("v{}", updates::VERSION), 13, colors().muted),
                        icon("rt", colors().link)
                    ]
                    .spacing(8)
                    .align_y(Center),
                    Updates(updates::Action::Open),
                    colors().raised,
                )
                .padding([8, 10])
                .width(Fill),
            );
        }
        if a.prefs_error {
            options = options.push(txt(
                tr("No se pudo guardar la configuración."),
                13,
                colors().err,
            ));
        }
        let options = options.padding(iced::Padding::new(14.).left(18.).right(SCROLL_GUTTER));
        let contents = container(scroller(options)).max_height(a.size.height - 92.);
        modal(
            body,
            column![heading, line(), contents].into(),
            Settings,
            480.,
        )
    } else if let Some(id) = a.confirm {
        let label = if id == HOME {
            tr("Cerrar todas las sesiones").into()
        } else {
            localized_format!(
                "Desconectar {}",
                "Disconnect {}",
                a.tabs
                    .iter()
                    .find(|t| t.id == id)
                    .map_or_else(String::new, |t| short(&t.profile.name, 52))
            )
        };
        let cancel = if id == HOME {
            ConfirmExit(false)
        } else {
            ConfirmClose(false)
        };
        let ok = if id == HOME {
            ConfirmExit(true)
        } else {
            ConfirmClose(true)
        };
        let prompt = column![
            bold(label, 22, colors().text),
            txt(
                if id == HOME && !a.windows.is_empty() {
                    tr("Se cerrarán también las conexiones RDP de las ventanas independientes.")
                } else {
                    tr("Se cerrará la conexión RDP. El estado del escritorio dependerá del servidor.")
                },
                14,
                colors().muted
            ),
            row![
                action("x", tr("Cancelar"), cancel.clone(), colors().text, colors().raised),
                action("power", tr("Desconectar"), ok, colors().err, colors().selected)
            ]
            .spacing(12)
        ]
        .spacing(20);
        overlay(body, prompt.into(), cancel)
    } else if a.switcher {
        let mut list = Column::new().spacing(8);
        for (index, t) in a.all_tabs().enumerate() {
            let detached = index >= a.tabs.len();
            let desc = row![
                icon(
                    if detached {
                        "detach"
                    } else if t.id == a.active {
                        "check"
                    } else {
                        "monitor"
                    },
                    colors().focus
                ),
                bold(short(&t.profile.name, 18), 15, colors().text),
                gap(),
                txt(t.profile.engine, 13, colors().muted),
                dot(if t.live() {
                    colors().ok
                } else if t.error.is_some() {
                    colors().err
                } else {
                    colors().warn
                })
            ]
            .align_y(Center)
            .spacing(ICON_GAP);
            list = list.push(
                btn(
                    desc,
                    Select(t.id),
                    if index == a.switch_focus {
                        colors().selected
                    } else {
                        NONE
                    },
                )
                .padding(12)
                .width(Fill),
            )
        }
        let choices = column![
            row![
                bold(tr("Sesiones"), 21, colors().text),
                gap(),
                ib("x", tr("Cerrar"), Switch, colors().muted)
            ]
            .align_y(Center),
            scroller(list)
                .spacing(0)
                .id("session-list")
                .height(Length::Shrink),
            line(),
            action(
                "plus",
                tr("Nueva conexión"),
                OpenNew,
                colors().link,
                if a.switch_focus == a.all_tabs().count() {
                    colors().selected
                } else {
                    NONE
                }
            )
        ]
        .spacing(12);
        overlay(
            body,
            container(choices).max_height(a.size.height - 110.).into(),
            Switch,
        )
    } else {
        body
    }
}

pub fn resizable(body: El<'_>) -> El<'_> {
    use mouse::Interaction::*;
    use window::Direction::*;
    let edge = |dir, w: Length, h: Length| {
        let cursor = match dir {
            North | South => ResizingVertically,
            East | West => ResizingHorizontally,
            NorthEast | SouthWest => ResizingDiagonallyUp,
            NorthWest | SouthEast => ResizingDiagonallyDown,
        };
        mouse_area(space().width(w).height(h))
            .on_press(Resize(dir))
            .interaction(cursor)
    };
    let strip = Length::Fixed(4.);
    let corner = Length::Fixed(10.);
    let grips = column![
        row![
            edge(NorthWest, corner, strip),
            edge(North, Fill, strip),
            edge(NorthEast, corner, strip)
        ],
        row![edge(West, strip, Fill), gap(), edge(East, strip, Fill)].height(Fill),
        row![
            edge(SouthWest, corner, strip),
            edge(South, Fill, strip),
            edge(SouthEast, corner, strip)
        ]
    ];
    stack![body, grips].into()
}

#[cfg(test)]
mod row_tests {
    use super::*;

    #[test]
    fn catalog_preserves_scroll_extent_and_resets_after_search() {
        let mut a = App::empty(Preferences::default());
        let page = |a: &App| Rows::new(a, List::Catalog, 500, 37., 740.);
        assert_eq!(page(&a).range, 0..25);
        a.desk.offsets[List::Catalog as usize] = 250. * 37.;
        let middle = page(&a);
        assert_eq!(middle.range, 246..275);
        assert_eq!(
            middle.before + middle.after + middle.range.len() as f32 * 37.,
            500. * 37.
        );
        a.desk.offsets[List::Catalog as usize] = 499. * 37.;
        assert_eq!(page(&a).range, 475..500);
        let _ = a.update(Filter("test".into()));
        assert_eq!(page(&a).range, 0..25);
        assert!(Rows::new(&a, List::Catalog, 0, 37., 740.).range.is_empty());
    }
}
