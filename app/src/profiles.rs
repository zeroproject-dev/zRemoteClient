use crate::session::Profile;
use anyhow::{Context, Result};
use directories::{BaseDirs, ProjectDirs};
use std::{fs, path::PathBuf};

pub fn file() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    #[cfg(feature = "test-desktop")]
    if std::env::args().any(|v| v == "--verificar") {
        return std::env::var_os("ZRC_TEST_OUTPUT").map(|p| PathBuf::from(p).join("perfiles.json"));
    }
    Some(
        ProjectDirs::from("", "", "zRemoteClient")?
            .config_dir()
            .join("perfiles.json"),
    )
}
pub fn load() -> Result<Vec<Profile>> {
    if cfg!(test)
        || (cfg!(feature = "test-desktop") && std::env::args().any(|s| s == "--verificar"))
    {
        return Ok(Vec::new());
    }
    if let Some(path) = file().filter(|p| p.exists()) {
        return Ok(serde_json::from_slice(&fs::read(path)?)?);
    }
    #[derive(serde::Deserialize)]
    struct Catalog {
        connections: Vec<Profile>,
    }
    let Some(base) = BaseDirs::new() else {
        return Ok(vec![]);
    };
    let legacy = base.home_dir().join(".config/sway-rdp/connections.json");
    if !legacy.exists() {
        return Ok(vec![]);
    }
    // Read a projection of the legacy entries. Never edit the source catalog.
    let mut catalog: Catalog = serde_json::from_slice(&fs::read(legacy)?)?;
    for p in &mut catalog.connections {
        p.credential_id = None;
        p.follow_folder = false;
        p.sharing = Default::default();
        p.route = Default::default();
        p.microphone = false;
        p.all_screens = false;
        p.nla = p.name.to_ascii_lowercase().starts_with("win");
        if !crate::native::available() {
            p.engine = crate::session::Engine::IronRDP
        }
    }
    catalog.connections.sort_by_key(|p| p.name.to_lowercase());
    Ok(catalog.connections)
}
pub fn save(profiles: &[Profile]) -> Result<()> {
    let file = file().context("Carpeta de perfiles no disponible.")?;
    write_json(&file, profiles)
}

pub fn write_json(file: &std::path::Path, data: &(impl serde::Serialize + ?Sized)) -> Result<()> {
    fs::create_dir_all(file.parent().unwrap())?;
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, serde_json::to_vec_pretty(data)?)?;
    fs::rename(tmp, file)?;
    Ok(())
}

const MAX_BYTES: usize = 1024 * 1024;
const PORTABLE: &str = "zRemoteClient/1";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Json,
    Rdp,
}
impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Rdp => "rdp",
        }
    }
    pub fn filename(self) -> &'static str {
        match self {
            Self::Json => crate::tr("conexiones.json"),
            Self::Rdp => crate::tr("conexion.rdp"),
        }
    }
}

// Deliberate allowlist. A new local Profile field must never silently enter a backup.
#[derive(serde::Serialize)]
struct PortableProfile<'a> {
    name: &'a str,
    server: &'a str,
    #[serde(skip_serializing_if = "crate::access::Route::direct")]
    route: &'a crate::access::Route,
    username: &'a str,
    engine: crate::session::Engine,
    nla: bool,
    clipboard: crate::paste::Direction,
    audio: crate::audio::Playback,
    limits: crate::limits::Limits,
    #[serde(skip_serializing_if = "Option::is_none")]
    resolution: Option<crate::display::Resolution>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    force_adaptive: bool,
    folder: &'a str,
    favorite: bool,
}

fn encode(items: &[Profile], format: Format) -> Result<Vec<u8>> {
    anyhow::ensure!(!items.is_empty(), "Selecciona al menos un perfil.");
    for p in items {
        p.address()
            .context("Hay un equipo o puerto inválido en la selección.")?;
        anyhow::ensure!(
            !p.username.contains(char::is_control),
            "Revisa el usuario del perfil."
        );
    }
    let bytes = match format {
        Format::Json => {
            #[derive(serde::Serialize)]
            struct Backup<'a> {
                format: &'static str,
                connections: Vec<PortableProfile<'a>>,
            }
            let connections = items
                .iter()
                .map(|p| PortableProfile {
                    name: &p.name,
                    server: &p.server,
                    route: &p.route,
                    username: &p.username,
                    engine: p.engine,
                    nla: p.nla,
                    clipboard: p.clipboard,
                    audio: p.audio,
                    limits: p.limits,
                    resolution: p.resolution,
                    force_adaptive: p.force_adaptive,
                    folder: &p.folder,
                    favorite: p.favorite,
                })
                .collect();
            serde_json::to_vec_pretty(&Backup {
                format: PORTABLE,
                connections,
            })?
        }
        Format::Rdp => {
            let [p] = items else {
                anyhow::bail!("Selecciona un solo perfil para .rdp.")
            };
            anyhow::ensure!(
                p.route.direct(),
                "Para conservar la ruta de conexión elige JSON."
            );
            // Use only validated, single-line fields. Never copy arbitrary RDP directives.
            let (host, port) = p.address()?;
            let host = if host.contains(':') {
                format!("[{host}]")
            } else {
                host
            };
            let mut content = format!("\u{feff}full address:s:{host}:{port}\r\n");
            if !p.username.is_empty() {
                content.push_str(&format!("username:s:{}\r\n", p.username));
            }
            content.push_str(&format!("enablecredsspsupport:i:{}\r\n", u8::from(p.nla)));
            if let Some(r) = p.resolution {
                content.push_str(&format!(
                    "desktopwidth:i:{}\r\ndesktopheight:i:{}\r\n",
                    r.width, r.height
                ));
            }
            // .rdp has no focus policy. Always require a local opt-in for capture.
            let mode = if p.audio == crate::audio::Playback::Muted {
                2
            } else {
                0
            };
            content.push_str(&format!("audiomode:i:{mode}\r\naudiocapturemode:i:0\r\n"));
            // The standard RDP switch cannot express a single allowed direction.
            // Never silently expand a restricted profile to two-way access.
            let enabled = p.clipboard == crate::paste::Direction::Both;
            content.push_str(&format!("redirectclipboard:i:{}\r\n", u8::from(enabled)));
            content.encode_utf16().flat_map(u16::to_le_bytes).collect()
        }
    };
    anyhow::ensure!(
        bytes.len() <= MAX_BYTES,
        "El archivo superaría 1 MB. Selecciona menos perfiles."
    );
    Ok(bytes)
}

pub fn export(raw: &str, items: &[Profile], format: Format) -> Result<PathBuf> {
    use std::io::Write;
    let mut path = local_path(raw)?.to_owned();
    anyhow::ensure!(
        path.is_absolute() && path.file_name().is_some() && !path.is_dir(),
        "Indica una ruta completa con el nombre de archivo."
    );
    let ext = format.extension();
    if path.extension().is_none() {
        path.set_extension(ext);
    }
    anyhow::ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case(ext)),
        "El destino debe terminar en .{ext}."
    );
    let data = encode(items, format)?;
    // Do not truncate any existing file, including the live profile catalog.
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => {
            anyhow::anyhow!("El archivo ya existe. Elige otro nombre.")
        }
        _ => anyhow::anyhow!("No se pudo crear el archivo. Revisa la carpeta y los permisos."),
    })?;
    if file.write_all(&data).and_then(|_| file.sync_all()).is_err() {
        drop(file);
        let _ = fs::remove_file(&path);
        anyhow::bail!("No se pudo completar la exportación.");
    }
    Ok(path)
}

fn local_path(raw: &str) -> Result<&std::path::Path> {
    let path = std::path::Path::new(raw.trim().trim_matches('"'));
    #[cfg(windows)]
    anyhow::ensure!(
        !path.to_string_lossy().starts_with(['\\', '/'])
            && !path.to_string_lossy().chars().skip(2).any(|c| c == ':'),
        "Usa una ruta de archivo local."
    );
    Ok(path)
}

/// Read a bounded, local profile catalog. Only connection fields understood by
/// the native client are imported. Never execute or pass through .rdp options.
pub fn import(raw: &str, saved: &[Profile]) -> Result<Vec<Profile>> {
    use std::io::Read;
    let path = local_path(raw)?;
    let ext = path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    anyhow::ensure!(
        matches!(ext.as_str(), "rdp" | "json"),
        "Selecciona un archivo .rdp o .json."
    );
    let mut data = zeroize::Zeroizing::new(Vec::new());
    anyhow::ensure!(path.is_file(), "No se encontró el archivo.");
    fs::File::open(path)
        .context("No se puede abrir el archivo.")?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut data)?;
    anyhow::ensure!(data.len() <= MAX_BYTES, "El tamaño máximo es 1 MB.");
    let decoded = if data.starts_with(&[255, 254]) || data.starts_with(&[254, 255]) {
        anyhow::ensure!(data.len().is_multiple_of(2), "Archivo UTF-16 incompleto.");
        let words = zeroize::Zeroizing::new(
            data[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|x| {
                    if data[0] == 255 {
                        u16::from_le_bytes(*x)
                    } else {
                        u16::from_be_bytes(*x)
                    }
                })
                .collect::<Vec<_>>(),
        );
        String::from_utf16(&words).context("Codificación UTF-16 inválida.")?
    } else {
        std::str::from_utf8(&data)?
            .trim_start_matches('\u{feff}')
            .to_string()
    };
    let decoded = zeroize::Zeroizing::new(decoded);
    parse_import(&decoded, ext == "rdp", saved)
}

fn parse_import(text: &str, rdp: bool, saved: &[Profile]) -> Result<Vec<Profile>> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Catalog {
        List(Vec<Profile>),
        Object {
            format: Option<String>,
            connections: Vec<Profile>,
        },
    }
    let mut portable = false;
    let incoming = if rdp {
        let mut p = Profile {
            nla: true,
            ..crate::blank()
        };
        let mut domain = "";
        let mut gateway = "";
        let mut use_gateway = false;
        let mut port = None;
        let (mut width, mut height) = (None, None);
        for line in text.lines() {
            let mut parts = line.splitn(3, ':');
            if let (Some(key), Some(_), Some(value)) = (parts.next(), parts.next(), parts.next()) {
                let value = value.trim();
                match key.trim().to_ascii_lowercase().as_str() {
                    "desktopwidth" => width = value.parse().ok(),
                    "desktopheight" => height = value.parse().ok(),
                    "full address" => p.server = value.into(),
                    "gatewayhostname" => gateway = value,
                    "gatewayusagemethod" => use_gateway = matches!(value, "1" | "2" | "3"),
                    "server port" => {
                        port = Some(value.parse::<u16>().context("Puerto RDP inválido.")?)
                    }
                    "username" => p.username = value.into(),
                    "domain" => domain = value,
                    "enablecredsspsupport" => p.nla = value != "0",
                    "audiomode" => {
                        p.audio = if value == "0" {
                            crate::audio::Playback::Focused
                        } else {
                            crate::audio::Playback::Muted
                        }
                    }
                    "redirectclipboard" => {
                        p.clipboard = if value == "1" {
                            crate::paste::Direction::Both
                        } else {
                            crate::paste::Direction::Off
                        };
                    }
                    _ => {}
                }
            }
        }
        if let (Some(w), Some(h)) = (width, height) {
            p.resolution = crate::display::Resolution::new(w, h, false).ok();
        }
        if use_gateway && !gateway.is_empty() {
            p.route = crate::access::Route {
                method: crate::access::Method::Gateway,
                via: gateway.to_owned(),
                review: true,
            };
            p.engine = crate::Engine::FreeRDP;
        }
        if let Some(port) = port {
            let (host, _) = p.address()?;
            p.server = if host.contains(':') {
                format!("[{host}]:{port}")
            } else {
                format!("{host}:{port}")
            };
        }
        if !domain.is_empty() && !p.username.is_empty() && !p.username.contains(['\\', '@']) {
            p.username = format!("{domain}\\{}", p.username)
        }
        vec![p]
    } else {
        match serde_json::from_str(text).context("Catálogo de perfiles inválido.")? {
            Catalog::List(v) => v,
            Catalog::Object {
                format,
                connections,
            } => {
                portable = format.as_deref() == Some(PORTABLE);
                connections
            }
        }
    };
    let mut result = vec![];
    let key = |p: &Profile| {
        (
            p.target(),
            p.username.clone(),
            // An .rdp file doesn't select a rendering engine.
            (!rdp).then(|| p.engine.to_string()),
            p.nla,
            // Named aliases of the same account are distinct in our own backups.
            portable.then(|| (p.name.clone(), p.folder.clone())),
        )
    };
    let mut known: std::collections::HashSet<_> = saved.iter().map(key).collect();
    for mut p in incoming {
        if !known.insert(key(&p)) {
            continue;
        }
        if let Ok((host, _)) = p.address() {
            if p.name.trim().is_empty() {
                p.name = host;
            }
            p.credential_id = None;
            p.follow_folder = false;
            p.sharing = Default::default();
            p.route.review = !p.route.direct();
            // Device permissions are local and never granted by imports.
            p.microphone = false;
            p.all_screens = false;
            p.last_used = 0;
            result.push(p);
        }
    }
    anyhow::ensure!(!result.is_empty(), "No hay perfiles válidos nuevos.");
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Profile {
        Profile {
            name: "Contabilidad".into(),
            server: "[::1]:3399".into(),
            username: r"LAB\josé".into(),
            folder: "Área privada".into(),
            follow_folder: true,
            route: Default::default(),
            sharing: Default::default(),
            engine: crate::session::Engine::IronRDP,
            favorite: true,
            nla: true,
            clipboard: crate::paste::Direction::Both,
            audio: Default::default(),
            limits: Default::default(),
            resolution: None,
            force_adaptive: false,
            microphone: false,
            all_screens: false,
            credential_id: Some("private-reference".into()),
            last_used: 123456789,
        }
    }

    #[test]
    fn portable_backup_restores_aliases_but_not_local_state() {
        let p = sample();
        let alias = Profile {
            name: "Otro nombre".into(),
            ..p.clone()
        };
        let data = encode(&[p.clone(), alias.clone()], Format::Json).unwrap();
        let text = std::str::from_utf8(&data).unwrap();
        for forbidden in [
            "credential_id",
            "private-reference",
            "follow_folder",
            "last_used",
            "123456789",
            "password",
            "certificate",
        ] {
            assert!(!text.contains(forbidden));
        }
        let restored = parse_import(text, false, &[]).unwrap();
        assert_eq!(restored.len(), 2);
        assert_eq!(restored[0].name, p.name);
        assert_eq!(restored[0].username, p.username);
        assert_eq!(restored[0].engine, p.engine);
        assert_eq!(restored[0].folder, p.folder);
        assert!(restored[0].nla && restored[0].favorite);
        assert!(restored[0].credential_id.is_none() && restored[0].last_used == 0);
        assert_eq!(parse_import(text, false, &[p]).unwrap()[0].name, alias.name);
        assert!(parse_import(text, false, &restored).is_err());
    }

    #[test]
    fn old_profiles_get_limits_and_portable_backups_keep_them() {
        let old: Profile = serde_json::from_str(r#"{"server":"pc"}"#).unwrap();
        assert_eq!(
            (old.limits.fps, old.limits.background, old.limits.mbps),
            (60, 10, 20)
        );
        let mut p = sample();
        p.limits = crate::limits::Limits {
            fps: 45,
            background: 5,
            mbps: 0,
            ..Default::default()
        };
        let data = encode(std::slice::from_ref(&p), Format::Json).unwrap();
        let imported = parse_import(std::str::from_utf8(&data).unwrap(), false, &[]).unwrap();
        assert_eq!(imported[0].limits, p.limits);
        for invalid in [
            r#""fps":0"#,
            r#""fps":121"#,
            r#""background":80"#,
            r#""mbps":1001"#,
        ] {
            let json = format!(r#"{{"server":"pc","limits":{{{invalid}}}}}"#);
            assert!(serde_json::from_str::<Profile>(&json).is_err());
        }
    }

    #[test]
    fn routes_in_catalogs_must_be_approved_before_use() {
        let mut p = Profile {
            server: "rdp.test".into(),
            ..Default::default()
        };
        p.route.method = crate::access::Method::Ssh;
        p.route.via = "jump".into();
        let json = String::from_utf8(encode(&[p.clone()], Format::Json).unwrap()).unwrap();
        let imported = &parse_import(&json, false, &[]).unwrap()[0];
        assert_eq!(imported.target(), p.target());
        assert!(imported.route.review && imported.route.validate(imported).is_err());
        assert!(encode(&[p], Format::Rdp).is_err());
        let gateway = &parse_import(
            "full address:s:pc\ngatewayhostname:s:gw.test:447\ngatewayusagemethod:i:1",
            true,
            &[],
        )
        .unwrap()[0];
        assert_eq!(gateway.route.gateway(), Some(("gw.test".into(), 447)));
        assert!(gateway.route.review);
    }
    #[test]
    fn audio_round_trip_preserves_playback_without_granting_microphone() {
        use crate::audio::Playback;
        let old: Profile = serde_json::from_str(r#"{"server":"pc"}"#).unwrap();
        assert_eq!(old.audio, Playback::Focused);
        assert!(!old.microphone);
        let mut p = sample();
        p.microphone = true;
        p.sharing = crate::sharing::Sharing {
            drive: Some("private-folder".into()),
            printers: true,
        };
        for mode in [Playback::Focused, Playback::Always, Playback::Muted] {
            p.audio = mode;
            let local: Profile = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
            assert!(local.microphone);
            assert_eq!(local.sharing, p.sharing);
            assert_eq!(local.audio, mode);
            let data = encode(std::slice::from_ref(&p), Format::Json).unwrap();
            let json = std::str::from_utf8(&data).unwrap();
            assert!(!json.contains("microphone"));
            assert!(!json.contains("private-folder") && !json.contains("sharing"));
            let mut tampered: serde_json::Value = serde_json::from_str(json).unwrap();
            tampered["connections"][0]["sharing"] = serde_json::to_value(&p.sharing).unwrap();
            let altered = parse_import(&tampered.to_string(), false, &[])
                .unwrap()
                .remove(0);
            assert!(altered.sharing.empty());
            let imported = parse_import(json, false, &[]).unwrap().remove(0);
            assert!(!imported.microphone);
            assert_eq!(imported.audio, mode);
        }
        let rdp = parse_import(
            "full address:s:pc\naudiomode:i:2\naudiocapturemode:i:1",
            true,
            &[],
        )
        .unwrap()
        .remove(0);
        assert!(!rdp.microphone);
        assert_eq!(rdp.audio, Playback::Muted);
        assert!(
            !parse_import(r#"[{"server":"pc","microphone":true}]"#, false, &[]).unwrap()[0]
                .microphone
        );
    }
    #[test]
    fn fixed_dimensions_survive_backups_and_rdp_files() {
        let mut p = sample();
        p.resolution = Some(crate::display::Resolution::new(1728, 972, true).unwrap());
        let backup = encode(std::slice::from_ref(&p), Format::Json).unwrap();
        let data = parse_import(std::str::from_utf8(&backup).unwrap(), false, &[]).unwrap();
        assert_eq!(data[0].resolution, p.resolution);
        let rdp = encode(std::slice::from_ref(&p), Format::Rdp).unwrap();
        let text = String::from_utf16(
            &rdp.as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let parsed = parse_import(text.trim_start_matches('\u{feff}'), true, &[]).unwrap();
        assert_eq!(
            parsed[0].resolution,
            Some(crate::display::Resolution::new(1728, 972, false).unwrap())
        );
        assert!(
            serde_json::from_str::<Profile>(r#"{"resolution":{"width":0,"height":1080}}"#).is_err()
        );
    }
    #[test]
    fn exported_rdp_is_single_and_cannot_inject_other_options() {
        let p = sample();
        let bytes = encode(std::slice::from_ref(&p), Format::Rdp).unwrap();
        let content = String::from_utf16(
            &bytes
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(
            content,
            "\u{feff}full address:s:[::1]:3399\r\nusername:s:LAB\\josé\r\nenablecredsspsupport:i:1\r\naudiomode:i:0\r\naudiocapturemode:i:0\r\nredirectclipboard:i:1\r\n"
        );
        assert!(encode(&[p.clone(), p.clone()], Format::Rdp).is_err());
        let bad = Profile {
            username: "ana\r\nredirectclipboard:i:1".into(),
            ..p
        };
        assert!(encode(&[bad], Format::Rdp).is_err());
        assert!(encode(&[], Format::Json).is_err());
        assert!(
            encode(
                &[Profile {
                    name: "a".repeat(MAX_BYTES),
                    ..sample()
                }],
                Format::Json
            )
            .is_err()
        );
    }

    #[test]
    fn export_and_reimport_never_replaces_a_file() {
        for format in [Format::Json, Format::Rdp] {
            let base =
                std::env::temp_dir().join(format!("zrc-test-{}", crate::vault::new_id().unwrap()));
            let raw = base.to_str().unwrap();
            let p = sample();
            let path = export(raw, std::slice::from_ref(&p), format).unwrap();
            let restored = import(path.to_str().unwrap(), &[]).unwrap();
            assert_eq!(restored[0].server, p.server);
            assert_eq!(restored[0].username, p.username);
            assert_eq!(restored[0].nla, p.nla);
            let original = fs::read(&path).unwrap();
            let changed = Profile {
                server: "other.local".into(),
                ..p
            };
            assert!(export(raw, &[changed], format).is_err());
            assert_eq!(fs::read(&path).unwrap(), original);
            fs::remove_file(path).unwrap();
            assert!(export(&format!("{raw}.txt"), &[sample()], format).is_err());
        }
    }

    #[test]
    fn import_keeps_supported_connection_fields_only() {
        let text = "full address:s:lab.local\r\nserver port:i:3390\r\nusername:s:ana\r\ndomain:s:DEV\r\npassword 51:b:secret\r\n";
        let imported = parse_import(text, true, &[]).unwrap();
        assert_eq!(imported[0].username, "DEV\\ana");
        assert_eq!(imported[0].server, "lab.local:3390");
        assert!(imported[0].nla);
        assert!(!serde_json::to_string(&imported).unwrap().contains("secret"));
        assert!(parse_import(text, true, &imported).is_err());
        assert!(parse_import("not a profile", true, &[]).is_err());
    }
    #[test]
    fn no_imported_vault_references_or_passwords() {
        let list = parse_import(r#"[{"server":"demo.local","credential_id":"0123456789abcdef0123456789abcdef","password":"fake"}]"#, false, &[]).unwrap();
        assert!(list[0].credential_id.is_none());
        assert!(!serde_json::to_string(&list).unwrap().contains("fake"));
        assert!(
            parse_import(
                "full address:s:DEMO.local:3389\nenablecredsspsupport:i:0",
                true,
                &list
            )
            .is_err()
        );
    }
    #[test]
    fn windows_utf16_rdp_and_custom_port() {
        let path = std::env::temp_dir().join(format!(
            "zrc-import-{}.rdp",
            crate::vault::new_id().unwrap()
        ));
        let file = "\u{feff}full address:s:[::1]\r\nserver port:i:3399\r\nusername:s:josé\r\nenablecredsspsupport:i:0\r\npassword 51:b:ignored\r\n";
        fs::write(
            &path,
            file.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let imported = import(path.to_str().unwrap(), &[]);
        fs::remove_file(path).unwrap();
        let items = imported.unwrap();
        assert_eq!(items[0].server, "[::1]:3399");
        assert!(!items[0].nla);
        assert_eq!(items[0].username, "josé");
        assert!(!serde_json::to_string(&items).unwrap().contains("ignored"));
    }
    #[test]
    fn clipboard_policy_survives_json_and_rdp_does_not_widen_access() {
        use crate::paste::Direction;
        for clipboard in Direction::ALL {
            let profile = Profile {
                clipboard,
                ..sample()
            };
            let json = encode(std::slice::from_ref(&profile), Format::Json).unwrap();
            let loaded = parse_import(std::str::from_utf8(&json).unwrap(), false, &[]).unwrap();
            assert_eq!(loaded[0].clipboard, clipboard);
            let rdp = encode(&[profile], Format::Rdp).unwrap();
            let lines = String::from_utf16(
                &rdp.as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_le_bytes)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            let loaded = parse_import(lines.trim_start_matches('\u{feff}'), true, &[]).unwrap();
            assert_eq!(
                loaded[0].clipboard,
                if clipboard == Direction::Both {
                    Direction::Both
                } else {
                    Direction::Off
                }
            );
        }
    }

    #[test]
    fn legacy_catalogs_get_default_workspace_fields() {
        let data = r#"{"connections":[
            {"server":"pc.local","name":"PC"},
            {"server":"pc.local","name":"Duplicate"}
        ]}"#;
        let list = parse_import(data, false, &[]).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].clipboard, crate::paste::Direction::Both);
        assert_eq!(list[0].folder, "");
        assert_eq!(list[0].last_used, 0);
    }
}
