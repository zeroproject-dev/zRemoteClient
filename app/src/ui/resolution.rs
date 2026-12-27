//! The popup stays over the desktop so changing size never changes the viewport.
use super::*;
use crate::display::{Action as A, Choice, Editor};
use iced::widget::column;

fn option(label: impl ToString, selected: bool, press: A) -> El<'static> {
    let ink = if selected {
        colors().link
    } else {
        colors().text
    };
    let fill = if selected {
        colors().selected
    } else {
        colors().raised
    };
    let mut content = Row::new().align_y(Center).spacing(5);
    if selected {
        content = content.push(icon("check", ink));
    }
    btn(
        container(content.push(bold(label, 13, ink)))
            .center_x(Fill)
            .center_y(30),
        Screen(press),
        fill,
    )
    .width(Fill)
    .into()
}

pub(super) fn popup<'a>(a: &App, t: &Tab, edit: &Editor, body: El<'a>) -> El<'a> {
    let width = 366_f32.min(a.size.width - 16.);
    let y = if a.full { 8. } else { workspace::BAR * 2. + 4. };
    let x = (a.size.width - width - if a.size.width >= 640. { 56. } else { 8. }).max(0.);
    let [w, h] = t.size;
    let close = Screen(A::Close);
    let title = row![
        icon("monitor", colors().link),
        bold(tr("Pantalla y resolución"), 14, colors().text),
        gap(),
        ib("x", tr("Cerrar · Esc"), close.clone(), colors().muted),
    ]
    .align_y(Center)
    .spacing(8);
    let actual = row![
        dot(colors().ok),
        txt(short(&t.profile.name, 23), 13, colors().text),
        gap(),
        mono(format!("{w} × {h}"), 13, colors().link)
    ]
    .align_y(Center)
    .spacing(7);
    let adaptive = edit.choice == Choice::Adaptive;
    let mut menu = column![
        title,
        actual,
        line(),
        bold(tr("Resolución remota"), 13, colors().muted),
        row![
            option(
                Mode::Adaptive.label(),
                adaptive,
                A::Select(Choice::Adaptive)
            ),
            tip(
                option(tr("Fijar actual"), false, A::Freeze),
                tr("Fijar resolución actual")
            )
        ]
        .spacing(6)
    ]
    .spacing(10);
    let mut presets = Column::new().spacing(5);
    for pair in Choice::PRESETS[1..].chunks(2) {
        let mut buttons = Row::new().spacing(6);
        for &choice in pair {
            buttons = buttons.push(option(choice, choice == edit.choice, A::Select(choice)));
        }
        presets = presets.push(buttons);
    }
    menu = menu.push(presets);
    if edit.choice == Choice::Custom {
        let [width, height] = &edit.dimensions;
        menu = menu.push(
            row![
                connections::input(tr("Ancho en píxeles"), width, |s| Screen(A::Dimension(
                    0, s
                )))
                .id("screen-width"),
                txt("×", 14, colors().muted),
                connections::input(tr("Alto en píxeles"), height, |s| Screen(A::Dimension(
                    1, s
                )))
                .id("screen-height"),
            ]
            .align_y(Center)
            .spacing(8),
        );
    }
    if !adaptive {
        menu = menu
            .push(bold(tr("Ajuste de imagen"), 13, colors().muted))
            .push(
                row![
                    tip(
                        option(tr("Ajustar"), edit.scale == Mode::Fit, A::Scale(Mode::Fit)),
                        tr("Mantener proporciones")
                    ),
                    option(
                        Mode::Stretch.label(),
                        edit.scale == Mode::Stretch,
                        A::Scale(Mode::Stretch)
                    ),
                    tip(
                        option("1:1", edit.scale == Mode::Native, A::Scale(Mode::Native)),
                        tr("Un píxel por píxel")
                    ),
                ]
                .spacing(5),
            );
    }
    menu = menu.push(line()).push(tip(
        check(tr("Guardar para esta conexión"), edit.remember, |v| {
            Screen(A::Remember(v))
        }),
        tr("Guardar en el perfil o crear uno si la conexión es temporal"),
    ));
    let mismatch = t
        .profile
        .resolution
        .is_some_and(|r| [u32::from(r.width), u32::from(r.height)] != t.size);
    if let Some(error) = edit.error {
        menu = menu.push(txt(tr(error), 12, colors().err));
    } else if mismatch || t.fallback || (edit.applied && t.mode == Mode::Adaptive) {
        let (rw, rh) = t.requested;
        let pending = t
            .resizing
            .is_some_and(|at| at.elapsed() < Duration::from_secs(3));
        let (text, ink) = if pending {
            (
                localized_format!("Solicitando {rw} × {rh}…", "Requesting {rw} × {rh}…"),
                colors().muted,
            )
        } else if t.fallback || mismatch {
            (
                tr("El servidor mantuvo su resolución. La sesión sigue abierta.").to_owned(),
                colors().warn,
            )
        } else {
            (t.resize_status(), colors().muted)
        };
        menu = menu.push(txt(text, 12, ink));
    }
    let saved = edit.applied && edit.remember;
    let note = if saved {
        tr("Perfil guardado")
    } else if !edit.remember {
        tr("Solo esta sesión")
    } else {
        ""
    };
    menu = menu.push(
        row![
            txt(note, 12, if saved { colors().ok } else { colors().muted }),
            gap(),
            action(
                "check",
                tr("Aplicar"),
                Screen(A::Apply),
                Color::WHITE,
                colors().cta
            )
        ]
        .align_y(Center),
    );
    let panel = container(scroller(menu.padding(iced::Padding::new(14.).top(8.))))
        .max_height((a.size.height - y - 8.).max(100.))
        .width(width)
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
    let outside = mouse_area(container(space()).width(Fill).height(Fill)).on_press(close);
    stack![
        body,
        opaque(outside),
        iced::widget::pin(opaque(panel)).x(x).y(y)
    ]
    .into()
}
