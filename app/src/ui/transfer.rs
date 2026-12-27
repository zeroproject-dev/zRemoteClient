//! Compact import preview and selection for portable RDP files.
use super::*;
use crate::{
    profiles::Format,
    workspace::{Action::*, Dialog},
};
use iced::widget::column;

fn tab(label: &str, glyph: &str, active: bool, target: Dialog) -> El<'static> {
    let color = if active {
        colors().link
    } else {
        colors().muted
    };
    let title = row![icon(glyph, color), bold(label, 14, color)]
        .align_y(Center)
        .spacing(7);
    let mark = container(space())
        .height(2)
        .width(Fill)
        .style(move |_| surface(if active { colors().focus } else { NONE }));
    let control = column![container(title).center_x(Fill).center_y(42), mark].width(114);
    if active {
        control.into()
    } else {
        btn(control, Work(TransferTab(target)), NONE).into()
    }
}

fn formats(chosen: Format) -> El<'static> {
    let mut options = Row::new().spacing(2);
    for (format, label) in [
        (Format::Json, tr("Catálogo JSON")),
        (Format::Rdp, tr("Archivo RDP")),
    ] {
        let active = format == chosen;
        options = options.push(
            btn(
                container(bold(
                    label,
                    13,
                    if active {
                        colors().link
                    } else {
                        colors().muted
                    },
                ))
                .center_x(Fill)
                .center_y(28),
                Work(ExportFormat(format)),
                if active { colors().selected } else { NONE },
            )
            .width(Fill),
        );
    }
    row![
        bold(tr("Formato"), 13, colors().text),
        gap(),
        container(options)
            .padding(2)
            .width(266)
            .style(|_| box_style(colors().side, colors().edge))
    ]
    .align_y(Center)
    .into()
}

fn selection(a: &App) -> El<'static> {
    let export = &a.desk.export;
    let single = export.format == Format::Rdp;
    let count = export.selected.len();
    let mut label = row![
        bold(
            if single {
                tr("Elige un perfil").to_string()
            } else {
                localized_format!(
                    "Perfiles · {count} de {}",
                    "Profiles · {count} of {}",
                    a.saved.len()
                )
            },
            13,
            colors().text
        ),
        gap()
    ]
    .align_y(Center);
    if !single {
        let toggle = if count == a.saved.len() {
            tr("Quitar selección")
        } else {
            tr("Elegir todos")
        };
        label = label.push(btn(txt(toggle, 13, colors().link), Work(ExportAll), NONE));
    }
    let mut list = Column::new().spacing(2);
    let visible = Rows::new(a, List::Export, a.saved.len(), 32., 126.);
    list = Rows::pad(list, visible.before, 2.);
    for i in visible.range {
        let p = &a.saved[i];
        let on = export.selected.contains(&i);
        let mark: El = if on {
            icon("check", Color::WHITE)
        } else {
            space().into()
        };
        let check = container(mark).center_x(17).center_y(17).style(move |_| {
            surface(if on { colors().cta } else { colors().side }).border(
                iced::border::rounded(if single { 9 } else { 4 })
                    .width(1)
                    .color(if on { colors().focus } else { colors().edge }),
            )
        });
        let detail = if p.username.is_empty() {
            p.server.clone()
        } else {
            format!("{} · {}", p.server, p.username)
        };
        let item = row![
            check,
            container(
                bold(
                    short(&p.name, 21),
                    13,
                    if on { colors().text } else { colors().muted }
                )
                .wrapping(iced::widget::text::Wrapping::None)
            )
            .width(146)
            .clip(true),
            container(
                txt(short(&detail, 31), 12, colors().muted)
                    .wrapping(iced::widget::text::Wrapping::None)
            )
            .width(Fill)
            .clip(true),
            txt(
                p.engine,
                12,
                if on { colors().link } else { colors().muted }
            )
        ]
        .align_y(Center)
        .spacing(8)
        .padding([0, 8])
        .height(30);
        list = list.push(tip(
            btn(
                item,
                Work(ExportOne(i)),
                if on { colors().selected } else { NONE },
            )
            .width(Fill),
            &format!(
                "{} · {} · {}",
                p.name,
                detail,
                if p.nla { "NLA" } else { "TLS" }
            ),
        ));
    }
    list = Rows::pad(list, visible.after, 2.);
    let scroll = scrollable(list)
        .on_scroll(|v| Scrolled(List::Export, v.absolute_offset().y))
        .spacing(4)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new().width(4).scroller_width(4),
        ));
    column![label, container(scroll).max_height(126)]
        .spacing(6)
        .into()
}

fn preview(a: &App) -> El<'static> {
    let mut list = Column::new().spacing(6);
    let visible = Rows::new(a, List::Preview, a.desk.pending.len(), 62., 136.);
    list = Rows::pad(list, visible.before, 6.);
    for p in &a.desk.pending[visible.range] {
        let name = bold(short(&p.name, 29), 13, colors().text);
        let account = if p.username.is_empty() {
            tr("Sin usuario")
        } else {
            &p.username
        };
        list = list.push(
            column![
                row![
                    name,
                    gap(),
                    txt(
                        if p.nla { "NLA" } else { tr("TLS sin NLA") },
                        12,
                        colors().muted
                    )
                ]
                .align_y(Center),
                mono(&p.server, 12, colors().link),
                txt(account, 12, colors().muted)
            ]
            .spacing(3)
            .height(56)
            .clip(true),
        );
    }
    list = Rows::pad(list, visible.after, 6.);
    column![
        bold(
            localized_format!(
                "Perfiles nuevos · {}",
                "New profiles · {}",
                a.desk.pending.len()
            ),
            13,
            colors().text
        ),
        container(scroller(list).on_scroll(|v| Scrolled(List::Preview, v.absolute_offset().y)))
            .max_height(136)
    ]
    .spacing(8)
    .into()
}

fn path_field(a: &App, export: bool) -> El<'static> {
    let hint = if export {
        a.desk.export.format.filename()
    } else {
        tr("Archivo .rdp o .json")
    };
    let input = connections::input(hint, &a.desk.file_path, |s| Work(FilePath(s)))
        .on_submit(Work(Submit))
        .id("file-path");
    let browse = btn(
        container(
            row![
                icon("folder", colors().link),
                bold(
                    if a.desk.picking {
                        tr("Eligiendo…")
                    } else {
                        tr("Examinar…")
                    },
                    13,
                    colors().link
                )
            ]
            .align_y(Center)
            .spacing(7),
        )
        .padding([0, 11])
        .center_y(CONTROL_HEIGHT),
        Work(PickFile),
        colors().raised,
    );
    let mut label = row![
        bold(
            if export {
                tr("Archivo de destino")
            } else {
                tr("Archivo de origen")
            },
            13,
            colors().text
        ),
        gap()
    ]
    .align_y(Center);
    let raw = a.desk.file_path.trim().trim_matches('"');
    if let Some(name) = std::path::Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        && raw != name
    {
        let visible = if name.chars().count() > 32 {
            format!(
                "{}…{}",
                name.chars().take(18).collect::<String>(),
                name.chars()
                    .skip(name.chars().count() - 12)
                    .collect::<String>()
            )
        } else {
            name.to_string()
        };
        label = label.push(tip(
            container(txt(visible, 12, colors().link).wrapping(iced::widget::text::Wrapping::None))
                .max_width(300)
                .clip(true),
            name,
        ));
    }
    column![label, row![input, browse].spacing(8).align_y(Center)]
        .spacing(5)
        .into()
}

pub(super) fn view(a: &App, kind: Dialog) -> El<'static> {
    let exporting = kind == Dialog::Export;
    let data = &a.desk.export;
    let head = row![
        tab(
            tr("Importar"),
            "upload",
            kind == Dialog::Import,
            Dialog::Import
        ),
        tab(tr("Exportar"), "download", exporting, Dialog::Export),
        tab(
            tr("Sincronizar"),
            "lock",
            kind == Dialog::Sync,
            Dialog::Sync
        ),
        gap(),
        ib("x", tr("Cerrar · Esc"), Work(Cancel), colors().muted)
    ]
    .align_y(Center)
    .padding([0, 10]);
    let mut body = Column::new().spacing(12).padding([16, 18]);
    let mut footer = row![gap()].spacing(8).align_y(Center).padding([12, 18]);
    if kind == Dialog::Sync {
        use crate::sync::Action as S;
        let panel = &a.desk.sync;
        let input = super::connections::input(tr("Ruta de la carpeta"), &panel.folder, |v| {
            Sync(S::Folder(v))
        })
        .id("sync-folder");
        let phrase = super::connections::input(tr("Frase de cifrado"), &panel.pass, |v| {
            Sync(S::Phrase(zeroize::Zeroizing::new(v)))
        })
        .secure(true);
        let button = if panel.done {
            Work(Cancel)
        } else if panel.plan.is_some() {
            Sync(S::Apply)
        } else {
            Sync(S::Compare)
        };
        body=body.push(bold(tr("Carpeta de sincronización"),14,colors().text))
            .push(row![input,ib("folder",tr("Elegir carpeta"),Sync(S::Pick),colors().link)].spacing(6).align_y(Center))
            .push(txt(tr("Usa la misma carpeta compartida en cada equipo. Se guardará zRemoteClient.zrcsync."),13,colors().muted))
            .push(phrase.on_submit(button.clone()))
            .push(txt(tr("Mínimo 12 caracteres. Guarda la frase en un lugar seguro para abrir el archivo en otros equipos."),12,colors().muted))
            .push(check(tr("En conflictos, preferir la versión del archivo"),panel.prefer_file,|v|Sync(S::PreferFile(v))))
            .push(txt(tr("Combina perfiles, plantillas, espacios, atajos y apariencia. Mantiene en este equipo las credenciales y los permisos locales."),13,colors().muted));
        if let Some(plan) = &panel.plan {
            let (profiles, spaces, templates) = plan.counts();
            let (conflicts, added) = (plan.conflicts, plan.added);
            let result = localized_format!(
                "{profiles} perfiles · {spaces} espacios · {templates} plantillas",
                "{profiles} profiles · {spaces} workspaces · {templates} templates"
            );
            let summary = localized_format!(
                "{added} perfiles nuevos aquí · {conflicts} diferencias",
                "{added} new profiles here · {conflicts} differences"
            );
            let decision = if plan.creating() {
                tr("Se creará un archivo cifrado nuevo.")
            } else if panel.prefer_file {
                tr("Las diferencias se resolverán con los datos del archivo.")
            } else {
                tr("Las diferencias se resolverán con los datos locales.")
            };
            body = body
                .push(line())
                .push(bold(result, 13, colors().text))
                .push(txt(summary, 13, colors().link))
                .push(txt(decision, 13, colors().warn));
        }
        if panel.done {
            body = body.push(bold(tr("Configuración sincronizada"), 13, colors().ok));
        }
        if let Some(error) = &a.desk.error {
            body = body.push(txt(tr(error), 13, colors().err));
        }
        if panel.busy {
            footer = footer.push(
                container(txt(tr("Procesando…"), 13, colors().muted)).center_y(CONTROL_HEIGHT),
            );
        } else {
            if !panel.done {
                footer = footer.push(action(
                    "x",
                    tr("Cancelar"),
                    Work(Cancel),
                    colors().text,
                    colors().raised,
                ));
            }
            let label = if panel.done {
                tr("Listo")
            } else if panel.plan.is_some() {
                tr("Sincronizar")
            } else {
                tr("Comparar")
            };
            footer = footer.push(action("check", label, button, Color::WHITE, colors().cta));
        }
        return column![head, line(), body, line(), footer].into();
    }
    if let Some(path) = &data.completed {
        let count = data.selected.len();
        body = body
            .push(
                row![
                    icon("check", colors().ok),
                    bold(
                        if count == 1 {
                            tr("1 perfil exportado").into()
                        } else {
                            localized_format!(
                                "{count} perfiles exportados",
                                "{count} profiles exported"
                            )
                        },
                        14,
                        colors().text
                    )
                ]
                .align_y(Center)
                .spacing(7),
            )
            .push(
                container(scroller(
                    txt(path, 13, colors().muted).wrapping(iced::widget::text::Wrapping::Glyph),
                ))
                .max_height(100),
            );
        footer = footer.push(action(
            "check",
            tr("Listo"),
            Work(Cancel),
            colors().text,
            colors().cta,
        ));
    } else if exporting && a.saved.is_empty() {
        body = body.push(txt(
            tr("Guarda o importa un perfil para poder exportarlo."),
            13,
            colors().muted,
        ));
        footer = footer.push(action(
            "x",
            tr("Cerrar"),
            Work(Cancel),
            colors().text,
            colors().raised,
        ));
    } else {
        if exporting {
            let help = if data.format == Format::Json {
                tr(
                    "Conserva los límites y los ajustes de audio y portapapeles. Excluye contraseñas, certificados, historial y permisos de micrófono.",
                )
            } else {
                tr(
                    "El archivo .rdp desactiva el portapapeles si elegiste un solo sentido. Excluye contraseñas y certificados.",
                )
            };
            body = body
                .push(formats(data.format))
                .push(selection(a))
                .push(path_field(a, true))
                .push(txt(help, 13, colors().muted));
        } else {
            body = body.push(path_field(a, false))
                .push(txt(tr("Arrastra el archivo o pega su ruta. Solo se añadirán perfiles nuevos, sin contraseñas ni certificados."), 13, colors().muted));
            if !a.desk.pending.is_empty() {
                body = body.push(preview(a));
            }
        }
        if let Some(error) = &a.desk.error {
            body = body.push(txt(tr(error), 13, colors().err));
        }
        let (label, glyph) = if data.writing {
            (tr("Exportando…"), "download")
        } else if exporting {
            (tr("Exportar"), "download")
        } else if a.desk.pending.is_empty() {
            (tr("Revisar"), "search")
        } else {
            (tr("Importar"), "upload")
        };
        let ready = !a.desk.picking && !data.writing && (!exporting || !data.selected.is_empty());
        let c = if ready { Color::WHITE } else { colors().muted };
        if !data.writing {
            footer = footer.push(btn(
                container(txt(tr("Cancelar"), 13, colors().text))
                    .padding([0, 12])
                    .center_y(CONTROL_HEIGHT),
                Work(Cancel),
                NONE,
            ));
        }
        footer = footer.push(
            btn(
                container(
                    row![icon(glyph, c), bold(label, 13, c)]
                        .spacing(7)
                        .align_y(Center),
                )
                .padding([0, 14])
                .center_y(CONTROL_HEIGHT),
                Work(Submit),
                if ready { colors().cta } else { colors().raised },
            )
            .on_press_maybe(ready.then_some(Work(Submit))),
        );
    }
    column![head, line(), body, line(), footer].into()
}
