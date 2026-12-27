//! New and saved connections share a single local editor over the current workspace.
use super::*;
use iced::widget::{column, pick_list};

pub(super) fn input(
    hint: &str,
    value: &str,
    message: fn(String) -> Message,
) -> text_input::TextInput<'static, Message> {
    field(hint, value, message)
        .size(13)
        .padding([6, 10])
        .style(|_, status| {
            let edge = match status {
                text_input::Status::Focused { .. } => colors().focus,
                text_input::Status::Hovered => colors().muted,
                _ => colors().edge,
            };
            text_input::Style {
                background: colors().side.into(),
                border: iced::border::rounded(CONTROL_RADIUS).width(1).color(edge),
                icon: colors().muted,
                placeholder: colors().muted,
                value: colors().text,
                selection: colors().selection,
            }
        })
}

fn labeled(label: &str, widget: impl Into<El<'static>>) -> El<'static> {
    column![bold(label, 13, colors().text), widget.into()]
        .spacing(5)
        .width(Fill)
        .into()
}

#[derive(Clone, PartialEq, Eq)]
struct Folder(String);

impl std::fmt::Display for Folder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0.is_empty() {
            f.write_str(tr("Sin carpeta"))
        } else {
            f.write_str(&short(&self.0, 22))
        }
    }
}

fn folders(a: &App) -> El<'static> {
    let options = std::iter::once(Folder(String::new()))
        .chain(a.folders().into_iter().map(|s| Folder(s.to_owned())))
        .collect::<Vec<_>>();
    let selector = selector(options, Folder(a.form.folder.clone()), |folder: Folder| {
        Work(Action::SetFolder(folder.0))
    });
    row![
        selector,
        ib(
            "add-folder",
            tr("Nueva carpeta"),
            Work(Action::Show(workspace::Dialog::Folder)),
            colors().link
        )
    ]
    .spacing(4)
    .align_y(Center)
    .into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Bandwidth(u16);
impl std::fmt::Display for Bandwidth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            0 => f.write_str(tr("Sin límite")),
            n => write!(f, "{n} Mbps"),
        }
    }
}

pub(super) fn limits(
    current: limits::Limits,
    on_change: impl Fn(limits::Limits) -> Message + Copy + 'static,
    compact: bool,
) -> El<'static> {
    let options = |mut choices: Vec<u16>, value| {
        if !choices.contains(&value) {
            choices.push(value);
            choices.sort_unstable();
        }
        choices
    };
    use limits::Preset::*;
    let preset = selector(
        vec![Manual, Adaptive, Lan, Wifi, Slow],
        current.preset,
        move |preset| on_change(current.apply(preset)),
    );
    let network=row![
        tip(bold(tr("Rendimiento"),13,colors().text),tr("Los FPS y la descarga cambian al instante. La calidad y la compresión se negocian al conectar.")),gap(),container(preset).width(166)
    ].align_y(Center);
    let manual = move |values: limits::Limits| on_change(values.apply(Manual));
    let active = selector(
        options(vec![15, 24, 30, 45, 60, 90, 120], current.fps),
        current.fps,
        move |fps| {
            manual(limits::Limits {
                fps,
                background: current.background.min(fps),
                ..current
            })
        },
    );
    let mut backgrounds = options(
        vec![1, 5, 10, 15, 24, 30, 45, 60, 90, 120],
        current.background,
    );
    backgrounds.retain(|&v| v <= current.fps);
    let inactive = selector(backgrounds, current.background, move |background| {
        manual(limits::Limits {
            background,
            ..current
        })
    });
    let rates = options(
        vec![
            0, 1, 2, 5, 10, 15, 20, 25, 30, 40, 50, 75, 100, 150, 200, 500, 1000,
        ],
        current.mbps,
    );
    let bandwidth = selector(
        rates.into_iter().map(Bandwidth).collect(),
        Bandwidth(current.mbps),
        move |v| {
            manual(limits::Limits {
                mbps: v.0,
                ..current
            })
        },
    );
    let fps = row![
        labeled(tr("FPS con foco"), active),
        labeled(tr("FPS sin foco"), inactive)
    ]
    .spacing(12);
    let hint =
        tr("Incluye imagen, audio y archivos recibidos. Un límite bajo puede aumentar el retraso.");
    if compact {
        column![
            network,
            fps,
            row![
                tip(bold(tr("Descarga"), 13, colors().text), hint),
                gap(),
                container(bandwidth).width(142)
            ]
            .align_y(Center)
        ]
        .spacing(10)
        .into()
    } else {
        column![
            network,
            row![
                container(fps).width(FillPortion(2)),
                container(
                    column![
                        tip(bold(tr("Descarga"), 13, colors().text), hint),
                        bandwidth
                    ]
                    .spacing(5)
                )
                .width(FillPortion(1))
            ]
            .spacing(12)
        ]
        .spacing(8)
        .into()
    }
}

pub(super) fn playback(
    selected: audio::Playback,
    on_selected: impl Fn(audio::Playback) -> Message + 'static,
) -> El<'static> {
    use audio::Playback::*;
    selector(vec![Focused, Always, Muted], selected, on_selected)
}

pub(super) fn clipboard(
    selected: paste::Direction,
    on_selected: impl Fn(paste::Direction) -> Message + 'static,
) -> El<'static> {
    selector(paste::Direction::ALL.to_vec(), selected, on_selected)
}

fn selector<T: Clone + std::fmt::Display + PartialEq + 'static>(
    options: Vec<T>,
    selected: T,
    on_selected: impl Fn(T) -> Message + 'static,
) -> El<'static> {
    pick_list(options, Some(selected), on_selected)
        .padding([6, 10])
        .text_size(13)
        .text_line_height(iced::widget::text::LineHeight::Absolute(iced::Pixels(
            TEXT_LINE,
        )))
        .font(NORMAL)
        .width(Fill)
        .menu_height(180)
        .style(|_, status| pick_list::Style {
            text_color: colors().text,
            placeholder_color: colors().muted,
            handle_color: colors().muted,
            background: colors().side.into(),
            border: iced::border::rounded(CONTROL_RADIUS)
                .width(1)
                .color(match status {
                    pick_list::Status::Active => colors().edge,
                    pick_list::Status::Hovered => colors().muted,
                    pick_list::Status::Opened { .. } => colors().focus,
                }),
        })
        .menu_style(|theme| iced::widget::overlay::menu::Style {
            background: colors().side.into(),
            text_color: colors().text,
            selected_text_color: colors().link,
            selected_background: colors().selected.into(),
            border: iced::border::rounded(CONTROL_RADIUS)
                .width(1)
                .color(colors().edge),
            ..iced::widget::overlay::menu::default(theme)
        })
        .into()
}

fn engines(current: Engine) -> El<'static> {
    let mut choices = Row::new().spacing(2);
    for engine in [Engine::FreeRDP, Engine::IronRDP] {
        let selected = engine == current;
        let mut label = Row::new().align_y(Center).spacing(6);
        if selected {
            label = label.push(icon("check", colors().link));
        }
        label = label.push(bold(
            engine,
            13,
            if selected {
                colors().link
            } else {
                colors().muted
            },
        ));
        choices = choices.push(
            btn(
                container(label)
                    .center_x(Fill)
                    .center_y(CONTROL_HEIGHT - 4.),
                Choose(engine),
                if selected { colors().selected } else { NONE },
            )
            .width(Fill),
        );
    }
    container(choices)
        .padding(2)
        .style(|_| box_style(colors().side, colors().edge))
        .into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Scaling(Mode);
impl std::fmt::Display for Scaling {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0 == Mode::Fit {
            tr("Mantener proporciones")
        } else {
            self.0.label()
        })
    }
}
fn resolution(a: &App) -> El<'static> {
    use display::Choice;
    let current = a.form.resolution;
    let choice = if a.desk.custom_size.is_some() {
        Choice::Custom
    } else if current.is_none() && a.form.force_adaptive {
        Choice::Adaptive
    } else {
        current.map_or(Choice::Default, |r| Choice::Fixed(r.width, r.height))
    };
    let mut options = Choice::PRESETS.to_vec();
    if a.prefs.mode != Mode::Adaptive || choice == Choice::Adaptive {
        options.insert(1, Choice::Adaptive);
    }
    let select = selector(options, choice, FormResolution);
    let scaling: El = if let Some(r) = current {
        selector(
            vec![
                Scaling(Mode::Fit),
                Scaling(Mode::Stretch),
                Scaling(Mode::Native),
            ],
            Scaling(r.mode()),
            |s| FormScaling(s.0),
        )
    } else {
        container(txt(
            a.form.display_mode(a.prefs.mode).label(),
            13,
            colors().muted,
        ))
        .height(CONTROL_HEIGHT)
        .align_y(Center)
        .into()
    };
    let mut body = column![
        row![
            labeled(tr("Resolución al conectar"), select),
            labeled(tr("Ajuste de imagen"), scaling)
        ]
        .spacing(14)
    ]
    .spacing(10);
    if let Some([w, h]) = &a.desk.custom_size {
        body = body.push(
            row![
                labeled(
                    tr("Ancho en píxeles"),
                    input("1920", w, |s| Dimension(0, s)).id("fixed-width")
                ),
                labeled(
                    tr("Alto en píxeles"),
                    input("1080", h, |s| Dimension(1, s)).id("fixed-height")
                )
            ]
            .spacing(14),
        );
    }
    body.into()
}
fn access(a: &App) -> El<'static> {
    use crate::access::{Method::*, REVIEW};
    let route = &a.form.route;
    let mut body = column![
        row![
            container(bold(tr("Ruta de conexión"), 13, colors().text)).width(Fill),
            selector(vec![Direct, Ssh, Gateway], route.method, Access)
        ]
        .spacing(14)
        .align_y(Center)
    ]
    .spacing(6);
    let (label, hint, help) = match route.method {
        Direct => return body.into(),
        Ssh => (
            "Alias de OpenSSH",
            "bastion",
            "Usa una clave local o el agente SSH y una clave de host ya verificada.",
        ),
        Gateway => (
            "Servidor RD Gateway",
            "gateway.example.com:443",
            "FreeRDP usará la misma cuenta y contraseña para la puerta de enlace y el equipo con NLA.",
        ),
    };
    body = body
        .push(
            row![
                container(bold(tr(label), 13, colors().text)).width(Fill),
                container(input(hint, &route.via, Via)).width(Fill)
            ]
            .spacing(14)
            .align_y(Center),
        )
        .push(txt(tr(help), 12, colors().muted));
    if route.review {
        body = body.push(txt(tr(REVIEW), 12, colors().warn));
    }
    body.into()
}

fn resources(a: &App) -> El<'static> {
    use crate::sharing::Action as R;
    let p = &a.form;
    let mut rows = column![].spacing(8);
    let mut line = row![
        check(
            tr("Compartir mi micrófono con este equipo"),
            p.microphone,
            FormMic
        ),
        gap()
    ]
    .align_y(Center);
    if p.engine == Engine::FreeRDP {
        line = line.push(btn(
            container(bold(
                tr(if a.desk.resources {
                    "Ocultar recursos"
                } else if p.sharing.empty() {
                    "Recursos locales"
                } else {
                    "Recursos activos"
                }),
                13,
                if p.sharing.empty() {
                    colors().link
                } else {
                    colors().warn
                },
            ))
            .padding([6, 8]),
            Resources(R::Expand),
            colors().raised,
        ));
    }
    rows = rows.push(line);
    if a.desk.resources && p.engine == Engine::FreeRDP {
        let share = &p.sharing;
        rows = rows.push(check(
            tr("Compartir una carpeta o unidad"),
            share.drive.is_some(),
            |v| Resources(R::Drive(v)),
        ));
        if let Some(path) = share.drive.as_deref() {
            rows=rows.push(row![input(tr("Ruta local absoluta"),path,|s|Resources(R::Path(s))),ib("folder",tr("Elegir carpeta"),Resources(R::Pick),colors().link)].spacing(6).align_y(Center))
                .push(txt(tr(r"El remoto podrá leer, modificar y borrar archivos en la carpeta compartida como \\tsclient\ZRemote."),12,colors().warn));
        }
        if share.printers || native::printers_available() {
            rows = rows.push(check(
                tr("Compartir mis impresoras locales"),
                share.printers,
                |v| Resources(R::Printers(v)),
            ));
        } else {
            rows = rows.push(txt(
                tr("Impresión no disponible en este adaptador."),
                12,
                colors().muted,
            ));
        }
        if share.printers {
            rows = rows.push(txt(
                tr("El remoto podrá enviar trabajos a tus impresoras durante la sesión."),
                12,
                colors().warn,
            ));
        }
    }
    rows.into()
}
fn template_row(a: &App) -> El<'static> {
    use templates::{Action as T, Choice, Mode as M};
    let t = &a.desk.template;
    let p = &a.form;
    let mut line = row![].align_y(Center).spacing(4);
    if t.mode == M::Closed {
        let choices = a.templates.choices(&p.folder);
        line=line.push(container(tip(bold(tr("Plantilla"),13,colors().text),tr("Reutiliza motor, pantalla, audio, portapapeles y rendimiento. No incluye credenciales ni micrófono."))).width(Fill))
        .push(container(selector(choices,t.choice.clone(),|v|Template(T::Select(v)))).width(202))
        .push(ib("plus",tr("Guardar como plantilla"),Template(T::Edit(M::New)),colors().link));
        if matches!(&t.choice, Choice::Named(_)) {
            line = line.push(ib(
                "trash",
                tr("Eliminar plantilla"),
                Template(T::Edit(M::Delete)),
                colors().muted,
            ));
        }
        if !p.folder.is_empty() {
            if p.follow_folder {
                line = line.push(ib(
                    "trash",
                    tr("Quitar ajustes de la carpeta"),
                    Template(T::Edit(M::RemoveFolder)),
                    colors().muted,
                ));
            } else {
                line = line.push(ib(
                    "folder",
                    tr("Usar estos ajustes en la carpeta"),
                    Template(T::Edit(M::SetFolder)),
                    colors().link,
                ));
            }
        }
    } else {
        let (label, submit) = match t.mode {
            M::New => ("", "Guardar"),
            M::Delete => ("Los perfiles conservan sus ajustes.", "Eliminar plantilla"),
            M::SetFolder => (
                "Aplicar a perfiles que hereden de esta carpeta al volver a conectar.",
                "Usar en carpeta",
            ),
            M::RemoveFolder => (
                "Dejar de heredar y conservar los ajustes actuales.",
                "Quitar ajustes",
            ),
            M::Closed => unreachable!(),
        };
        line = if t.mode == M::New {
            line.push(
                input(tr("Nombre de la plantilla"), &t.name, |v| {
                    Template(T::Name(v))
                })
                .id("template-name")
                .on_submit(Template(T::Submit)),
            )
        } else {
            line.push(container(txt(tr(label), 13, colors().text)).width(Fill))
        };
        line = line
            .push(btn(
                container(bold(tr(submit), 13, colors().link)).padding([7, 9]),
                Template(T::Submit),
                colors().raised,
            ))
            .push(ib(
                "x",
                tr("Cancelar"),
                Template(T::Edit(M::Closed)),
                colors().muted,
            ));
    }
    let mut out = column![line].spacing(5);
    if let Some(error) = t.error {
        out = out.push(txt(tr(error), 13, colors().warn))
    }
    out.into()
}

pub(super) fn form(a: &App) -> El<'static> {
    let p = &a.form;
    let editing = a.editing.is_some();
    let stored = vault::key(p).is_some();
    let title = row![
        icon("monitor", colors().focus),
        pad(9.),
        bold(
            if editing {
                tr("Editar conexión RDP")
            } else {
                tr("Nueva conexión RDP")
            },
            16,
            colors().text
        ),
        gap(),
        ib(
            "star",
            if p.favorite {
                tr("Quitar de favoritos")
            } else {
                tr("Añadir a favoritos")
            },
            Work(Action::FavoriteForm),
            if p.favorite {
                colors().warn
            } else {
                colors().muted
            }
        ),
        ib("x", tr("Cerrar · Esc"), HideForm, colors().muted)
    ]
    .align_y(Center)
    .padding(iced::Padding::new(8.).left(18.).right(10.));

    let mut password_label = row![bold(tr("Contraseña"), 13, colors().text), gap()].align_y(Center);
    let sources = a.saved_sources();
    if a.reuse.is_some() {
        password_label = password_label.push(btn(
            txt(tr("Escribir"), 13, colors().link),
            Reuse(None),
            NONE,
        ));
    } else if !sources.is_empty() && a.secret.is_empty() {
        password_label = password_label
            .push(btn(
                txt(tr("Reutilizar"), 13, colors().link),
                Reuse(Some(accounts::Source::Choose)),
                NONE,
            ))
            .push(pad(8.));
    }
    if stored && a.reuse.is_none() {
        password_label = password_label.push(btn(
            txt(tr("Olvidar"), 13, colors().link),
            ForgetPassword,
            NONE,
        ));
    }
    let retry = a.feedback.as_ref().is_some_and(|(_, error)| *error);
    let control: El<'static> = if let Some(source) = a.reuse.clone() {
        let mut choices = vec![accounts::Source::Choose];
        choices.extend(sources);
        selector(choices, source, |v| Reuse(Some(v)))
    } else {
        input(
            if stored && a.remember_password && !retry {
                tr("Deja vacío para usar la guardada")
            } else if p.nla || a.remember_password {
                tr("Escribe la contraseña")
            } else {
                tr("Opcional")
            },
            &a.secret,
            Password,
        )
        .secure(true)
        .id("password")
        .into()
    };
    let password = column![password_label, control].spacing(5).width(Fill);
    let remember = check(
        if a.reuse.is_some() {
            tr("Guardar una copia")
        } else if stored && (!a.secret.is_empty() || retry) {
            tr("Actualizar contraseña")
        } else if stored {
            tr("Usar contraseña guardada")
        } else {
            tr("Recordar contraseña")
        },
        a.remember_password,
        RememberPassword,
    );
    let mut fields = column![
        row![
            labeled(
                tr("Equipo o IP"),
                input(tr("servidor:3389"), &p.server, Host).id("host")
            ),
            labeled(
                tr("Nombre del perfil"),
                input(tr("Opcional"), &p.name, Label).id("name")
            ),
        ]
        .spacing(14),
        row![
            labeled(
                tr("Usuario"),
                input(tr(r"Usuario o dominio\usuario"), &p.username, User).id("username")
            ),
            password,
        ]
        .spacing(14),
        row![
            container(tip(
                check(tr("Usar NLA"), p.nla, SetNla),
                tr("Autenticación a nivel de red · Si la desactivas, se usa TLS")
            ))
            .width(Fill),
            container(remember).width(Fill)
        ]
        .spacing(14),
        row![
            labeled(tr("Carpeta"), folders(a)),
            labeled(tr("Motor RDP"), engines(p.engine)),
        ]
        .spacing(14),
        access(a),
        template_row(a),
        row![
            container(tip(
                bold(tr("Portapapeles"), 13, colors().text),
                tr("Solo la sesión enfocada comparte texto, imágenes y archivos.")
            ))
            .width(Fill),
            clipboard(p.clipboard, FormClipboard),
        ]
        .spacing(14)
        .align_y(Center),
        row![
            container(tip(
                bold(tr("Audio remoto"), 13, colors().text),
                tr("Con foco solo reproduce el escritorio activo de la ventana enfocada.")
            ))
            .width(Fill),
            playback(p.audio, FormAudio)
        ]
        .spacing(14)
        .align_y(Center),
        if (p.engine==Engine::FreeRDP && crate::monitors::supported())||p.all_screens{
            let mut monitors=column![check(tr("Usar todos los monitores en pantalla completa"),p.all_screens,AllScreens)].spacing(8);
            if p.all_screens {
                monitors=monitors.push(txt(tr("Se solicitará la distribución local al conectar. En el mosaico se verá el escritorio completo."),12,colors().muted));
            }else{monitors=monitors.push(resolution(a));}
            monitors.into()
        }else{resolution(a)},
        limits(p.limits, FormLimits, false),
        resources(a),
    ]
    .spacing(12)
    .padding([16, 18]);

    if p.microphone {
        fields = fields.push(txt(tr("El remoto podrá usar el micrófono mientras esté conectado, incluso en segundo plano."),13,colors().warn));
    }
    if a.account_busy {
        fields = fields.push(txt(tr("Procesando…"), 13, colors().link));
    } else if let Some((message, error)) = &a.feedback {
        fields = fields.push(txt(
            tr(message),
            13,
            if *error { colors().err } else { colors().ok },
        ));
    } else if p.engine == Engine::FreeRDP && !native::available() {
        fields = fields.push(txt(
            tr("FreeRDP no está instalado. Puedes conectar con IronRDP."),
            13,
            colors().warn,
        ));
    }
    let actions = row![
        tip(
            btn(
                container(bold(
                    if editing {
                        tr("Guardar cambios")
                    } else {
                        tr("Guardar perfil")
                    },
                    13,
                    colors().link
                ))
                .padding([0, 12])
                .center_y(CONTROL_HEIGHT),
                Save,
                colors().raised
            ),
            tr("Guardar · Ctrl + S")
        ),
        gap(),
        btn(
            container(txt(tr("Cancelar"), 13, colors().text))
                .padding([0, 12])
                .center_y(CONTROL_HEIGHT),
            HideForm,
            NONE
        ),
        btn(
            container(
                row![
                    bold(tr("Conectar"), 13, Color::WHITE),
                    icon("enter", Color::WHITE)
                ]
                .align_y(Center)
                .spacing(8)
            )
            .padding([0, 14])
            .center_y(CONTROL_HEIGHT),
            Connect,
            colors().cta
        )
    ]
    .align_y(Center)
    .spacing(6)
    .padding([12, 18]);
    let body: El = if a.size.height < 715. || (a.desk.custom_size.is_some() && a.size.height < 775.)
    {
        scroller(fields)
            .height((a.size.height - 136.).max(100.))
            .into()
    } else {
        fields.into()
    };
    column![title, line(), body, line(), actions].into()
}
