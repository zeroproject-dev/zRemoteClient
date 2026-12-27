use super::*;
use crate::updates::{
    self, Action as U, Channel, State,
    feed::{Failure, Source},
};
use iced::widget::column;

fn option(label: &'static str, on: bool, msg: U) -> El<'static> {
    row![
        bold(tr(label), 13, colors().text).width(Fill),
        switch(on, Updates(msg))
    ]
    .align_y(Center)
    .spacing(10)
    .into()
}
pub(super) fn dialog<'a>(body: El<'a>, a: &App) -> El<'a> {
    let u = &a.updates;
    let p = a.prefs.updates;
    let supported = updates::install::enabled() || cfg!(feature = "test-desktop");
    let title = row![
        ib(
            "left",
            tr("Configuración"),
            Updates(U::Back),
            colors().muted
        ),
        bold(tr("Actualizaciones"), 16, colors().text),
        gap(),
        mono(format!("v{}", updates::VERSION), 13, colors().muted),
        ib("x", tr("Cerrar · Esc"), Settings, colors().muted)
    ]
    .spacing(8)
    .align_y(Center)
    .padding([8, 10]);
    let failed = matches!(u.state, State::Error(_) | State::PreviousFailed);
    let label = match u.state {
        State::Idle if !supported => "Actualizaciones administradas externamente",
        State::Idle => "Las descargas no interrumpen tus sesiones",
        State::Checking => "Comprobando actualizaciones…",
        State::Current => "Ya tienes la última versión",
        State::Available => "Nueva versión disponible",
        State::Downloading => "Descargando y verificando…",
        State::Ready if p.on_exit => "Se instalará al cerrar la aplicación",
        State::Ready => "Descarga verificada",
        State::PreviousFailed => "No se pudo instalar la actualización anterior",
        State::Error(Failure::Offline) => "No se pudo contactar con el servidor",
        State::Error(Failure::Invalid | Failure::Server) => "Respuesta de actualización no válida",
        State::Error(Failure::Signature) => "La firma o el archivo no son válidos",
        State::Error(Failure::Disk) => "No se pudo guardar la descarga",
    };
    let mut content = column![bold(
        tr(label),
        14,
        if failed { colors().err } else { colors().text }
    )]
    .spacing(10);
    #[cfg(target_os = "macos")]
    if u.state == State::PreviousFailed {
        content = content
            .push(txt(tr("Si macOS requiere autorización, puedes descargar la actualización e instalarla manualmente."), 13, colors().muted))
            .push(action("download", tr("Abrir página de descargas"), Updates(U::ManualDownload), colors().text, colors().raised));
    }
    if u.state == State::Ready {
        let brand = env!("ZRC_BRAND");
        content = content.push(txt(
            localized_format!(
                "Firma de actualización de {brand} verificada.",
                "{brand} update signature verified."
            ),
            13,
            colors().muted,
        ));
    }
    if let Some(r) = &u.release {
        let src = match r.source {
            Source::Dizt => "Dizt",
            Source::GitHub => "GitHub Releases",
        };
        content = content.push(mono(
            format!("v{}   ·   {src}", r.version),
            13,
            colors().link,
        ));
        if !r.notes.trim().is_empty() {
            content = content.push(txt(r.notes.trim(), 13, colors().muted))
        }
    }
    if let Some(at) = u.last {
        let m = at.elapsed().as_secs() / 60;
        content = content.push(txt(
            if m == 0 {
                tr("Comprobado hace menos de un minuto").to_string()
            } else {
                localized_format!(
                    "Última comprobación hace {m} min",
                    "Last checked {m} min ago"
                )
            },
            12,
            colors().muted,
        ))
    }
    if supported {
        match u.state {
            State::Available => {
                content = content.push(action(
                    "download",
                    tr("Descargar"),
                    Updates(U::Download),
                    colors().text,
                    colors().cta,
                ))
            }
            State::Checking | State::Downloading => {}
            State::Ready => {
                content = content.push(action(
                    "x",
                    tr("Descartar descarga"),
                    Updates(U::Discard),
                    colors().muted,
                    colors().raised,
                ));
            }
            _ => {
                content = content.push(action(
                    "refresh",
                    tr("Buscar actualizaciones"),
                    Updates(U::Check),
                    colors().text,
                    colors().cta,
                ))
            }
        }
        content=content.push(line())
            .push(preference(tr("Canal"),p.channel,[(Channel::Stable,tr("Estable")),(Channel::Beta,"Beta")],|v|Updates(U::Channel(v))))
            .push(option("Buscar automáticamente",p.automatic,U::Auto))
            .push(option("Descargar en segundo plano",p.download,U::DownloadPref))
            .push(option("Instalar al cerrar",p.on_exit,U::OnExit))
            .push(txt(tr("La instalación espera a que cierres la aplicación. Si la desactivas, la descarga se descarta al salir."),13,colors().muted));
        if p.channel == Channel::Stable {
            content = content.push(line()).push(option(
                "Usar GitHub si Dizt no responde",
                p.github,
                U::GitHub,
            ));
        }
        if a.prefs_error {
            content = content.push(txt(
                tr("No se pudo guardar la configuración."),
                13,
                colors().err,
            ))
        }
    } else {
        content = content.push(txt(
            tr("Actualiza desde la fuente de instalación de esta copia."),
            13,
            colors().muted,
        ))
    }
    let options = content.padding(iced::Padding::new(16.).right(SCROLL_GUTTER));
    modal(
        body,
        column![
            title,
            line(),
            container(scroller(options)).max_height(a.size.height - 100.)
        ]
        .into(),
        Settings,
        480.,
    )
}
