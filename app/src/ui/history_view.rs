use super::*;
use crate::history::{Action as A, Kind, View};
use iced::widget::column;

pub(super) fn show<'a>(app: &App, view: &View, body: El<'a>) -> El<'a> {
    let header = row![
        icon("clock", colors().link),
        bold(tr("Historial y diagnóstico"), 16, colors().text),
        gap(),
        ib("x", tr("Cerrar · Esc"), History(A::Close), colors().muted)
    ]
    .align_y(Center)
    .spacing(8);
    let search = connections::input(
        tr("Filtrar por equipo, evento o motor…"),
        &view.query,
        |s| History(A::Filter(s)),
    )
    .id("history-query");
    let mut entries = Column::new().spacing(1);
    let query = view.query.to_lowercase();
    let mut count = 0;
    for item in &app.history.entries {
        let label = item.kind.label();
        if !format!("{} {label} {}", item.name, item.engine)
            .to_lowercase()
            .contains(query.trim())
        {
            continue;
        }
        let color = match item.kind {
            Kind::Connected | Kind::Restored => colors().ok,
            Kind::Retrying | Kind::Certificate => colors().warn,
            k if k.failed() => colors().err,
            _ => colors().muted,
        };
        let [w, h] = item.size;
        let data = if let Some(code) = item.code {
            format!("0x{code:08X}")
        } else if w > 0 {
            format!("{w} × {h}")
        } else {
            String::new()
        };
        let summary = row![
            mono(item.stamp(), 11, colors().muted),
            dot(color),
            bold(short(&item.name, 17), 13, colors().text).width(136),
            txt(label, 13, colors().text).width(Fill),
            mono(data, 11, colors().muted),
            txt(item.engine, 12, colors().muted).width(64),
        ]
        .spacing(8)
        .align_y(Center);
        let mut lines = column![summary].spacing(5);
        let hint = item.kind.hint();
        if !hint.is_empty() {
            lines = lines.push(row![pad(128.), txt(hint, 12, colors().muted)]);
        }
        if count > 0 {
            entries = entries.push(line());
        }
        entries = entries.push(container(lines).padding([10, 0]));
        count += 1;
    }
    if count == 0 {
        entries = entries.push(
            container(txt(tr("Sin resultados"), 13, colors().muted))
                .center_x(Fill)
                .center_y(86),
        );
    }
    let list = container(scroller(entries.padding(iced::Padding::new(0.).right(12.))))
        .max_height((app.size.height - 245.).clamp(150., 420.));
    let footer = if view.confirm {
        row![
            bold(tr("¿Borrar todo el historial?"), 13, colors().text),
            gap(),
            action(
                "x",
                tr("Cancelar"),
                History(A::Confirm(false)),
                colors().text,
                NONE
            ),
            action(
                "trash",
                tr("Borrar"),
                History(A::Confirm(true)),
                colors().err,
                colors().raised
            )
        ]
    } else {
        row![
            switch(!app.prefs.no_history, History(A::Toggle)),
            txt(tr("Guardar historial local"), 13, colors().text),
            gap(),
            action(
                "trash",
                tr("Borrar"),
                History(A::Clear),
                colors().muted,
                NONE
            )
        ]
    }
    .align_y(Center)
    .spacing(9);
    let mut panel = column![
        header,
        search,
        txt(tr("Últimos 200 eventos · Hora UTC"), 12, colors().muted),
        line(),
        list,
        line(),
        footer
    ]
    .spacing(10)
    .padding(16);
    if app.history.error || app.prefs_error {
        panel = panel.push(txt(
            tr("No se pudo leer o guardar el historial."),
            12,
            colors().err,
        ));
    }
    modal(body, panel.into(), History(A::Close), 700.)
}
