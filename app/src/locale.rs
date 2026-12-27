//! Translate product-owned strings only. Saved names, server data, paths,
//! clipboard content and wire formats never pass through this catalog.
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Es,
    En,
}
#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    Dark,
    Light,
}

// One language for all windows, including file pickers on worker threads.
static ENGLISH: AtomicBool = AtomicBool::new(false);
static LIGHT: AtomicBool = AtomicBool::new(false);
pub fn apply(lang: Language, appearance: Appearance) {
    ENGLISH.store(lang == Language::En, Ordering::Relaxed);
    LIGHT.store(appearance == Appearance::Light, Ordering::Relaxed);
}
pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}
pub fn light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

pub fn tr(source: &str) -> &str {
    if english() { translate(source) } else { source }
}

pub fn failure(reason: &str) -> std::borrow::Cow<'_, str> {
    if english()
        && let Some(code) = reason
            .strip_prefix("FreeRDP no pudo conectar (0x")
            .and_then(|s| s.split_once(')'))
            .map(|(code, _)| code)
        && code.len() == 8
        && code.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return format!(
            "FreeRDP could not connect (0x{code}). Check the host, NLA and credentials."
        )
        .into();
    }
    tr(reason).into()
}

fn translate(source: &str) -> &str {
    match source {
        "Actualizaciones" => "Updates",
        "Si macOS requiere autorización, puedes descargar la actualización e instalarla manualmente." => {
            "If macOS requires approval, you can download and install the update manually."
        }
        "Abrir página de descargas" => "Open downloads page",
        "Actualizaciones administradas externamente" => "Externally managed updates",
        "Las descargas no interrumpen tus sesiones" => "Downloads keep your sessions connected",
        "Comprobando actualizaciones…" => "Checking for updates…",
        "Ya tienes la última versión" => "You’re up to date",
        "Nueva versión disponible" => "Update available",
        "Descargando y verificando…" => "Downloading and verifying…",
        "Se instalará al cerrar la aplicación" => "Will install when you quit",
        "Descarga verificada" => "Download verified",
        "No se pudo instalar la actualización anterior" => {
            "The previous update could not be installed"
        }
        "No se pudo contactar con el servidor" => "Could not reach the server",
        "Respuesta de actualización no válida" => "Invalid update response",
        "La firma o el archivo no son válidos" => "Invalid signature or package",
        "No se pudo guardar la descarga" => "Could not save the download",
        "Comprobado hace menos de un minuto" => "Checked less than a minute ago",
        "Descargar" => "Download",
        "Descartar descarga" => "Discard download",
        "Buscar actualizaciones" => "Check for updates",
        "Canal" => "Channel",
        "Estable" => "Stable",
        "Buscar automáticamente" => "Check automatically",
        "Descargar en segundo plano" => "Download in the background",
        "Instalar al cerrar" => "Install on exit",
        "La instalación espera a que cierres la aplicación. Si la desactivas, la descarga se descarta al salir." => {
            "Installation waits until you quit. If disabled, the download is discarded on exit."
        }
        "Usar GitHub si Dizt no responde" => "Use GitHub if Dizt is unavailable",
        "Actualiza desde la fuente de instalación de esta copia." => {
            "Use your original installation source to update this copy."
        }
        "Sincronizar" => "Sync",
        "Ruta de la carpeta" => "Folder path",
        "Frase de cifrado" => "Encryption passphrase",
        "Carpeta de sincronización" => "Sync folder",
        "Usa la misma carpeta compartida en cada equipo. Se guardará zRemoteClient.zrcsync." => {
            "Use the same shared folder on each computer. It will contain zRemoteClient.zrcsync."
        }
        "Mínimo 12 caracteres. Guarda la frase en un lugar seguro para abrir el archivo en otros equipos." => {
            "At least 12 characters. Keep the passphrase safe to open this file on other computers."
        }
        "En conflictos, preferir la versión del archivo" => {
            "Prefer the file version for conflicts"
        }
        "Combina perfiles, plantillas, espacios, atajos y apariencia. Mantiene en este equipo las credenciales y los permisos locales." => {
            "Merge profiles, templates, workspaces, shortcuts and appearance. Credentials and permissions stay on this device."
        }
        "Se creará un archivo cifrado nuevo." => "A new encrypted file will be created.",
        "Las diferencias se resolverán con los datos del archivo." => {
            "Use the file version for differences."
        }
        "Las diferencias se resolverán con los datos locales." => {
            "Use the local version for differences."
        }
        "Configuración sincronizada" => "Settings synced",
        "Comparar" => "Compare",
        "Clave incorrecta o archivo de sincronización dañado." => {
            "Incorrect passphrase or damaged sync file."
        }
        "No se pudo acceder a la carpeta de sincronización." => {
            "Could not access the sync folder."
        }
        "Los datos cambiaron desde la revisión. Vuelve a comparar." => {
            "The data changed after review. Compare again."
        }
        "No se pudo guardar la configuración local. Revisa los permisos y vuelve a comparar." => {
            "Could not save local settings. Check permissions and compare again."
        }
        "Usa una frase de al menos 12 caracteres." => {
            "Enter a passphrase of at least 12 characters."
        }
        "Usar todos los monitores en pantalla completa" => "Use all monitors in full screen",
        "Se solicitará la distribución local al conectar. En el mosaico se verá el escritorio completo." => {
            "Request the local screen layout on connection. The mosaic shows the full desktop."
        }
        "Se requieren de 2 a 16 pantallas con un área total de hasta 8192 × 8192 y 32 megapíxeles." => {
            "Use 2 to 16 displays with a combined area up to 8192 × 8192 and 32 megapixels."
        }
        "Usar varias pantallas requiere FreeRDP." => "Multiple displays require FreeRDP.",
        "Imágenes H.264" => "H.264 pictures",
        "Fallos de H.264" => "H.264 failures",
        "Decodificación H.264" => "H.264 decode time",
        "Datos H.264" => "H.264 data",
        "Datos progresivos" => "Progressive data",
        "Datos planares" => "Planar data",
        "Directa" => "Direct",
        "Túnel SSH" => "SSH tunnel",
        "Ruta de conexión" => "Connection route",
        "Alias de OpenSSH" => "OpenSSH alias",
        "Servidor RD Gateway" => "RD Gateway server",
        "Usa una clave local o el agente SSH y una clave de host ya verificada." => {
            "Use a local key or SSH agent and an already verified host key."
        }
        "FreeRDP usará la misma cuenta y contraseña para la puerta de enlace y el equipo con NLA." => {
            "FreeRDP will use the same credentials for the gateway and the computer with NLA."
        }
        "Usa un alias SSH local o un nombre de equipo válido." => {
            "Enter a local SSH alias or a valid hostname."
        }
        "Falló el túnel SSH. Comprueba el alias, la clave de host, el agente y el permiso de reenvío." => {
            "SSH tunnel failed. Check the alias, host key, agent and forwarding permission."
        }
        "No se pudo conectar mediante RD Gateway. Comprueba la dirección, el acceso y la cuenta." => {
            "Could not connect through RD Gateway. Check the address, permissions and account."
        }
        "Revisa la ruta importada y guarda el perfil antes de conectar." => {
            "Review the imported route and save the profile before connecting."
        }
        "Indica el servidor RD Gateway y un puerto válido." => {
            "Enter a valid RD Gateway server and port."
        }
        "RD Gateway requiere FreeRDP, NLA y un usuario." => {
            "RD Gateway requires FreeRDP, NLA and a username."
        }
        "Para conservar la ruta de conexión elige JSON." => {
            "Select JSON to keep the connection route."
        }
        "Igualar paneles · Arrastra los separadores para ajustar el tamaño" => {
            "Equalize panes · Drag the dividers to resize"
        }
        "Ampliar la sesión activa a la izquierda" => "Place the active session on the left",
        "Según la ventana" => "Window size",
        "Personalizada" => "Custom",
        "Resolución al conectar" => "Initial resolution",
        "Ajuste de imagen" => "Image scaling",
        "Mantener proporciones" => "Keep aspect ratio",
        "Ancho en píxeles" => "Width in pixels",
        "Alto en píxeles" => "Height in pixels",
        "Usa un ancho de 200 a 8192 y un alto de 200 a 4096 píxeles." => {
            "Use a width of 200 to 8192 and a height of 200 to 4096 pixels."
        }
        "No se pudieron leer los espacios de trabajo." => "Could not read the workspaces.",
        "No se pudo guardar el espacio de trabajo." => "Could not save the workspace.",
        "Abre las conexiones que quieras guardar." => "Open the connections you want to save.",
        "Guarda primero cada conexión como perfil y vuelve al mosaico." => {
            "Save each connection as a profile first, then return to the mosaic."
        }
        "El espacio ya no existe." => "The workspace no longer exists.",
        "Escribe un nombre de hasta 48 caracteres." => "Enter a name up to 48 characters long.",
        "Ese nombre ya pertenece a otro espacio." => "Another workspace already uses this name.",
        "Escribe la contraseña para conectar." => "Enter the password to connect.",
        "ESPACIOS DE TRABAJO" => "WORKSPACES",
        "Guardar espacio de trabajo" => "Save workspace",
        "Guardar distribución" => "Save layout",
        "Eliminar espacio" => "Delete workspace",
        "Mostrar todas las pestañas en el mosaico" => "Show all tabs in the mosaic",
        "Actualizar" => "Update",
        "Guardar" => "Save",
        "Eliminar" => "Delete",
        "Revisa los perfiles del espacio" => "Check workspace profiles",
        "Falta un perfil o cambió el destino. Abre los equipos y guarda de nuevo la distribución." => {
            "A profile is missing or its destination changed. Open the computers and save the layout again."
        }
        "Nombre del espacio" => "Workspace name",
        "El espacio guarda los perfiles, las proporciones y el panel activo. Las contraseñas se quedan en el almacén del sistema." => {
            "The workspace saves profiles, pane proportions and the active pane. Passwords stay in the system vault."
        }
        "Los perfiles y las conexiones abiertas se conservarán." => {
            "Profiles and open connections will be kept."
        }
        "Guardar también las conexiones sin perfil" => "Also save connections without a profile",
        "Con foco" => "Focused",
        "Siempre" => "Always",
        "Silencio" => "Muted",
        "Audio remoto" => "Remote audio",
        "Con foco solo reproduce el escritorio activo de la ventana enfocada." => {
            "Focused plays only the active desktop of the focused window."
        }
        "Compartir mi micrófono con este equipo" => "Share my microphone with this computer",
        "El remoto podrá usar el micrófono mientras esté conectado, incluso en segundo plano." => {
            "The remote computer can use your microphone while connected, even in the background."
        }
        "No se pudo abrir la salida de audio. Reintentando…" => {
            "Could not open audio output. Retrying…"
        }
        "Solo se oye la sesión enfocada." => "Only the focused session is audible.",
        "Se oye también en segundo plano." => "Audio also plays in the background.",
        "La reproducción está silenciada." => "Playback is muted.",
        "No se pudo abrir el micrófono local." => "Could not open the local microphone.",
        "Micrófono compartido hasta desconectar." => "Microphone shared until you disconnect.",
        "Micrófono desactivado" => "Microphone off",
        "Diagnóstico" => "Diagnostics",
        "Sin límite" => "Unlimited",
        "Límite automático" => "Adaptive limit",
        "Formato de audio" => "Audio format",
        "Datos de audio" => "Audio data",
        "Motivo del ajuste" => "Adjustment reason",
        "Latencia alta" => "High latency",
        "Aumento de latencia" => "Latency increase",
        "Tope de descarga" => "Download cap",
        "Carga de red" => "Network load",
        "Recuperación gradual" => "Gradual recovery",
        "Esperando actividad" => "Waiting for activity",
        "Rendimiento" => "Performance",
        "Capturar pantalla" => "Take screenshot",
        "Grabando esta sesión · Sin audio" => "Recording this session · No audio",
        "Solo esta sesión · PNG o AVI sin audio" => "This session only · PNG or silent AVI",
        "Capturas" => "Captures",
        "Plantilla" => "Template",
        "Impresión no disponible en este adaptador." => {
            "Printing is not available in this adapter."
        }
        "Elige una carpeta local existente con una ruta absoluta." => {
            "Choose an existing local folder with an absolute path."
        }
        "Elige la carpeta que podrá modificar el remoto" => {
            "Choose the folder the remote computer can modify"
        }
        "Este adaptador no incluye impresión. Desactiva la redirección de impresoras." => {
            "Printing is unavailable in this adapter. Turn off printer redirection."
        }
        "Los recursos locales requieren FreeRDP." => "Local resources require FreeRDP.",
        "Ocultar recursos" => "Hide resources",
        "Recursos locales" => "Local resources",
        "Recursos activos" => "Shared devices",
        "Compartir una carpeta o unidad" => "Share a folder or drive",
        "Ruta local absoluta" => "Absolute local path",
        "Elegir carpeta" => "Choose folder",
        r"El remoto podrá leer, modificar y borrar archivos en la carpeta compartida como \\tsclient\ZRemote." => {
            r"The remote computer can read, change and delete files in the folder shared as \\tsclient\ZRemote."
        }
        "Compartir mis impresoras locales" => "Share my local printers",
        "El remoto podrá enviar trabajos a tus impresoras durante la sesión." => {
            "The remote computer can send jobs to your printers while connected."
        }
        "Reutilizar" => "Reuse",
        "Guardar una copia" => "Save a copy",
        "Escribir" => "Type password",
        "Elegir perfil de origen" => "Choose source profile",
        "Elige un perfil de origen." => "Choose a source profile.",
        "Los perfiles cambiaron. Vuelve a elegir la contraseña." => {
            "Profiles changed. Choose the password again."
        }
        "Activa Guardar una copia para conservar esta contraseña." => {
            "Enable Save a copy to keep this password."
        }
        "Nombre de la plantilla" => "Template name",
        "Guardar como plantilla" => "Save as template",
        "Ajustes propios" => "Custom settings",
        "Heredar de la carpeta" => "Use folder defaults",
        "Eliminar plantilla" => "Delete template",
        "Quitar ajustes de la carpeta" => "Remove folder defaults",
        "Usar estos ajustes en la carpeta" => "Use as folder defaults",
        "Los perfiles conservan sus ajustes." => "Profiles keep their settings.",
        "Aplicar a perfiles que hereden de esta carpeta al volver a conectar." => {
            "Apply on next connection to profiles using these folder defaults."
        }
        "Usar en carpeta" => "Set defaults",
        "Dejar de heredar y conservar los ajustes actuales." => {
            "Stop inheriting and keep the current settings."
        }
        "Quitar ajustes" => "Remove defaults",
        "Reutiliza motor, pantalla, audio, portapapeles y rendimiento. No incluye credenciales ni micrófono." => {
            "Reuse engine, display, audio, clipboard and performance. Credentials and microphone stay separate."
        }
        "Elige un nombre único de hasta 36 caracteres." => {
            "Choose a unique name up to 36 characters."
        }
        "No se pudieron guardar las plantillas." => "Could not save templates.",
        "Imagen" => "Image",
        "Abrir carpeta de capturas" => "Open capture folder",
        "Grabar sesión" => "Record session",
        "Detener grabación" => "Stop recording",
        "Finalizando…" => "Finishing…",
        "AVI · Sin audio" => "AVI · No audio",
        "Grabación guardada al alcanzar el límite." => {
            "Recording saved at the size or duration limit."
        }
        "No se pudo guardar la captura. Comprueba el espacio disponible." => {
            "Could not save capture. Check available disk space."
        }
        "No se pudo abrir la carpeta." => "Could not open folder.",
        "Personalizado" => "Custom",
        "Automático" => "Automatic",
        "Enlace lento" => "Slow link",
        "Los FPS y la descarga cambian al instante. La calidad y la compresión se negocian al conectar." => {
            "FPS and download limits change immediately. Quality and compression are negotiated when connecting."
        }
        "FPS con foco" => "Focused FPS",
        "FPS sin foco" => "Unfocused FPS",
        "Descarga" => "Download",
        "Subida" => "Upload",
        "Incluye imagen, audio y archivos recibidos. Un límite bajo puede aumentar el retraso." => {
            "Includes display, audio and received files. A low limit may increase latency."
        }
        "En tiempo real" => "Live",
        "Límites de esta sesión" => "Session limits",
        "Para conservar los cambios, edita el perfil." => "Edit the profile to save changes.",
        "FPS visibles · Descarga · Subida · Latencia (RTT)" => {
            "Displayed FPS · Download · Upload · Latency (RTT)"
        }
        "Límites de conexión no válidos." => "Invalid connection limits.",
        "Ctrl izq." => "Left Ctrl",
        "Ctrl der." => "Right Ctrl",
        "Mayús izq." => "Left Shift",
        "Mayús der." => "Right Shift",
        "Alt izq." => "Left Alt",
        "Alt der." => "Right Alt",
        "Bloq Mayús" => "Caps Lock",
        "Espacio" => "Space",
        "Intro" => "Enter",
        "Supr" => "Delete",
        "Los atajos van a la sesión activa. Ctrl + Alt + Intro permite salir de pantalla completa." => {
            "Shortcuts go to the active session. Ctrl + Alt + Enter exits full screen."
        }
        "Ctrl + Alt + Intro siempre permite salir de pantalla completa." => {
            "Ctrl + Alt + Enter always exits full screen."
        }
        "Volver" => "Back",
        "Quitar" => "Remove",
        "Añadir asignación" => "Add mapping",
        "Pulsa la tecla de origen…" => "Press the source key…",
        "Pulsa las teclas…" => "Press keys…",
        "Restaurar valores originales" => "Reset to defaults",
        "Teclas enviadas a la sesión" => "Keys sent to the session",
        "Teclado y atajos" => "Keyboard and shortcuts",
        "Elige un atajo y pulsa la nueva combinación. Esc cancela." => {
            "Select a shortcut and press the new combination. Esc cancels."
        }
        "Atajo reservado o en uso. Prueba otra combinación con Ctrl, Alt o una tecla de función." => {
            "Shortcut reserved or in use. Try Ctrl, Alt or a function key."
        }
        "Capturar o liberar teclado" => "Capture or release keyboard",
        "Pestaña siguiente" => "Next tab",
        "Pestaña anterior" => "Previous tab",
        "Buscar conexiones" => "Search connections",
        "Liberar atajos del sistema" => "Release system shortcuts",
        "No se pudo abrir el archivo RDP." => "Could not open the RDP file.",
        "Hay varios perfiles. Indica el nombre con --profile o el usuario con /u." => {
            "Several profiles match. Specify --profile or /u."
        }
        "No se encontró el perfil solicitado." => "The requested profile was not found.",
        "Latencia (RTT)" => "Latency (RTT)",
        "Actualizaciones visibles" => "Visible updates",
        "Imagen decodificada" => "Decoded image",
        "Recibido" => "Received",
        "Enviado" => "Sent",
        "Gráficos" => "Graphics",
        "Nuevas sesiones" => "New sessions",
        "Reconectar si se pierde la red" => "Reconnect after a network loss",
        "Usar RDPGFX y H.264 si están disponibles" => "Use RDPGFX and H.264 when available",
        "Se perdió la conexión de red." => "The network connection was lost.",
        "En sesión" => "Connected",
        "Conectando" => "Connecting",
        "Verificar" => "Verify",
        "Interrumpida" => "Interrupted",
        "Sin comprobar" => "Unchecked",
        "Comprobando…" => "Checking…",
        "Puerto abierto" => "Port open",
        "Puerto cerrado" => "Port closed",
        "Sin respuesta" => "No response",
        "Sin resolver" => "Unresolved",
        "Controles de sesión" => "Session controls",
        "Cerrar controles" => "Close controls",
        "Teclado" => "Keyboard",
        "Capturar atajos del sistema" => "Capture system shortcuts",
        "No se pudieron capturar los atajos de Windows. La escritura normal sigue disponible." => {
            "Windows shortcuts could not be captured. You can still type normally."
        }
        "Los atajos van a la sesión activa. En pantalla completa, F11 sale al modo ventana." => {
            "Shortcuts go to the active session. Press F11 to exit full screen."
        }
        "Escribe en la sesión activa. Win y Alt + Tab se quedan en tu equipo." => {
            "Type in the active session. Win and Alt + Tab stay on this computer."
        }
        "Alternar" => "Toggle",
        "Portapapeles" => "Clipboard",
        "Portapapeles de esta sesión" => "Clipboard for this session",
        "Bidireccional" => "Bidirectional",
        "Anfitrión → remoto" => "Host → remote",
        "Remoto → anfitrión" => "Remote → host",
        "Desactivado" => "Disabled",
        "Solo la sesión enfocada comparte texto, imágenes y archivos." => {
            "Only the focused session shares text, images and files."
        }
        "Solo la sesión enfocada puede enviar contenido al anfitrión." => {
            "Only the focused session can send content to the host."
        }
        "El portapapeles se queda en cada equipo." => "The clipboard stays on each computer.",
        "Pegar del anfitrión" => "Paste from this computer",
        "El servidor no ha habilitado el portapapeles RDP." => {
            "The server has not enabled the RDP clipboard."
        }
        "Enviar Ctrl + Alt + Supr" => "Send Ctrl + Alt + Del",
        "Ventana" => "Window",
        "Salir de pantalla completa" => "Exit full screen",
        "Pantalla completa" => "Full screen",
        "Resolución" => "Resolution",
        "Conexión" => "Connection",
        "Motor RDP" => "RDP engine",
        "Resolución remota" => "Remote resolution",
        "Seguridad solicitada" => "Requested security",
        "Reintegrar en la ventana principal" => "Return to main window",
        "Abrir con otro motor" => "Open with another engine",
        "El certificado cambió" => "Certificate changed",
        "Verificar certificado" => "Verify certificate",
        "La huella es distinta de la guardada. Cancela si no puedes confirmar el cambio con el administrador." => {
            "The fingerprint differs from the saved one. Cancel if you cannot confirm the change with your administrator."
        }
        "Compara la huella SHA-256 con la del equipo antes de aceptar." => {
            "Compare this SHA-256 fingerprint with the one on the remote computer before accepting."
        }
        "Huella anterior" => "Previous fingerprint",
        "Huella recibida · SHA-256" => "Received fingerprint · SHA-256",
        "Reemplazar la huella guardada para este equipo y puerto" => {
            "Replace the saved fingerprint for this host and port"
        }
        "Recordar este certificado para este equipo y puerto" => {
            "Remember this certificate for this host and port"
        }
        "Cancelar" => "Cancel",
        "Aceptar y recordar" => "Accept and remember",
        "Aceptar una vez" => "Accept once",
        "Sesión interrumpida" => "Session interrupted",
        "Cerrar" => "Close",
        "Revisar conexión" => "Review connection",
        "Adaptar al tamaño del panel" => "Match the tile size",
        "Cambiar la resolución remota" => "Change the remote resolution",
        "Mantener las proporciones" => "Preserve aspect ratio",
        "Un píxel por píxel" => "Map each pixel 1:1",
        "Ocupar toda la ventana" => "Fill the window",
        "Configuración" => "Settings",
        "Cerrar · Esc" => "Close · Esc",
        "Resolución para nuevas conexiones" => "Resolution for new connections",
        "Mostrar barras al acercar el ratón al borde superior" => {
            "Show toolbars when the pointer reaches the top edge"
        }
        "Permitir que el servidor oculte el cursor" => "Let the server hide the pointer",
        "Comprobar equipos cada minuto" => "Check computers every minute",
        "Prueba el puerto TCP de los perfiles guardados sin iniciar sesión. Si no responde, el equipo podría estar fuera de la red." => {
            "Checks the TCP port of saved connections without signing in. A computer that does not respond may be off the network."
        }
        "Salir de pantalla completa · F11 o Ctrl + Alt + Intro" => {
            "Exit full screen · F11 or Ctrl + Alt + Enter"
        }
        "Liberar atajos · Ctrl + Alt + Mayús + F12" => {
            "Release shortcuts · Ctrl + Alt + Shift + F12"
        }
        "Pantalla completa · F11     Configuración · Ctrl + Alt + P" => {
            "Full screen · F11     Settings · Ctrl + Alt + P"
        }
        "No se pudo guardar la configuración." => "Could not save settings.",
        "Cerrar todas las sesiones" => "Close all sessions",
        "Se cerrarán también las conexiones RDP de las ventanas independientes." => {
            "This also closes the RDP connections in separate windows."
        }
        "Se cerrará la conexión RDP. El estado del escritorio dependerá del servidor." => {
            "This closes the RDP connection. The server determines what happens to the remote desktop."
        }
        "Desconectar" => "Disconnect",
        "Sesiones" => "Sessions",
        "Nueva conexión" => "New connection",
        "Sin carpeta" => "No folder",
        "Nueva carpeta" => "New folder",
        "Editar conexión RDP" => "Edit RDP connection",
        "Nueva conexión RDP" => "New RDP connection",
        "Quitar de favoritos" => "Remove from favorites",
        "Añadir a favoritos" => "Add to favorites",
        "Contraseña" => "Password",
        "Olvidar" => "Forget",
        "Deja vacío para usar la guardada" => "Leave blank to use the saved password",
        "Escribe la contraseña" => "Enter your password",
        "Opcional" => "Optional",
        "Actualizar contraseña" => "Update password",
        "Usar contraseña guardada" => "Use saved password",
        "Recordar contraseña" => "Remember password",
        "Equipo o IP" => "Computer or IP",
        "Nombre del perfil" => "Profile name",
        "Usuario" => "Username",
        "Usuario o dominio\\usuario" => "User or domain\\user",
        "Usar NLA" => "Use NLA",
        "Autenticación a nivel de red · Si la desactivas, se usa TLS" => {
            "Network Level Authentication · Turn off to use TLS"
        }
        "Carpeta" => "Folder",
        "Procesando…" => "Processing…",
        "FreeRDP no está instalado. Puedes conectar con IronRDP." => {
            "FreeRDP is not installed. You can connect with IronRDP."
        }
        "Guardar cambios" => "Save changes",
        "Guardar perfil" => "Save profile",
        "Guardar · Ctrl + S" => "Save · Ctrl + S",
        "Conectar" => "Connect",
        "Ir a la ventana independiente" => "Go to separate window",
        "Ir a sesión" => "Go to session",
        "Conectar con la contraseña guardada" => "Connect with the saved password",
        "Abrir conexión" => "Open connection",
        "Buscar equipos…" => "Search computers…",
        "Host o IP" => "Host or IP",
        "Conexión rápida · Host o IP" => "Quick connect · Host or IP",
        "Borrar" => "Clear",
        "Conexiones" => "Connections",
        "Ocultar panel" => "Hide sidebar",
        "Todos los equipos" => "All computers",
        "Favoritos" => "Favorites",
        "Recientes" => "Recent",
        "Comprobar puertos de los equipos guardados" => "Check ports on saved computers",
        "Editar perfil" => "Edit profile",
        "Guarda una conexión para verla aquí." => "Save a connection to see it here.",
        "Sin resultados" => "No results",
        "Importar / Exportar" => "Import / Export",
        "Arrastra fuera para separar" => "Drag outside to open in a separate window",
        "Arrastra a la ventana principal para reintegrar" => "Drag to the main window to reattach",
        "Cerrar pestaña" => "Close tab",
        "Mostrar conexiones" => "Show connections",
        "Equipos" => "Computers",
        "Equipos guardados" => "Saved computers",
        "Mosaico" => "Grid",
        "Abrir conexión · Ctrl Alt T" => "Open connection · Ctrl Alt T",
        "Sesiones · Ctrl Alt Espacio" => "Sessions · Ctrl Alt Space",
        "Minimizar" => "Minimize",
        "Maximizar o restaurar" => "Maximize or restore",
        "Cerrar ventana y reintegrar la sesión" => "Close window and reattach session",
        "Cerrar ventana" => "Close window",
        "Buscar conexión…" => "Search connections…",
        "Sin conexiones guardadas" => "No saved connections",
        "Sin coincidencias" => "No matches",
        "Dividir en columnas" => "Split into columns",
        "Dividir en filas" => "Split into rows",
        "Suelta en la ventana principal para reintegrar" => "Drop on the main window to reattach",
        "Suelta fuera de la ventana para separar" => "Drop outside the window to detach",
        "Suelta aquí para reintegrar la sesión" => "Drop here to reattach the session",
        "Reintegrar" => "Reattach",
        "Volver a la ventana principal sin desconectar" => {
            "Return to the main window without disconnecting"
        }
        "Separar en otra ventana" => "Open in separate window",
        "Liberar atajos del sistema · Ctrl Alt Mayús F12" => {
            "Release system shortcuts · Ctrl Alt Shift F12"
        }
        "Capturar atajos del sistema · Ctrl Alt Mayús F12" => {
            "Capture system shortcuts · Ctrl Alt Shift F12"
        }
        "Cambiar resolución" => "Change resolution",
        "Fijar actual" => "Lock current",
        "Fijar resolución actual" => "Lock current resolution",
        "Guardar para esta conexión" => "Save for this connection",
        "Guardar en el perfil o crear uno si la conexión es temporal" => {
            "Update the profile or create one for a temporary connection"
        }
        "Ajustar" => "Fit",
        "Aplicar" => "Apply",
        "Perfil guardado" => "Profile saved",
        "Solo esta sesión" => "This session only",
        "El servidor mantuvo su resolución. La sesión sigue abierta." => {
            "The server kept its resolution. The session is still open."
        }
        "Hay varios perfiles iguales. Edita el perfil que quieras guardar." => {
            "Multiple matching profiles. Edit the profile you want to save."
        }
        "Restaurar pestañas y ventanas al iniciar" => "Restore tabs and windows at startup",
        "Vuelve a abrir los perfiles y el mosaico anteriores. Las conexiones temporales esperan tu confirmación." => {
            "Reopen the last profiles and mosaic. Temporary connections wait for your confirmation."
        }
        "No se pudo restaurar la sesión anterior." => "Could not restore the previous session.",
        "No se pudo guardar la distribución de las ventanas." => {
            "Could not save the window layout."
        }
        "Revisa los datos de esta conexión antes de volver a abrirla." => {
            "Review the connection details before reopening it."
        }
        "Historial y diagnóstico" => "History and diagnostics",
        "Sesión iniciada" => "Session connected",
        "Reconectando…" => "Reconnecting…",
        "Conexión recuperada" => "Connection restored",
        "Sesión cerrada" => "Session closed",
        "Conexión de red perdida" => "Network connection lost",
        "Revisar credenciales" => "Check credentials",
        "Motor no disponible" => "Engine unavailable",
        "No se pudo conectar" => "Connection failed",
        "Comprueba la red y el acceso al puerto RDP." => {
            "Check network access and reachability of the RDP port."
        }
        "Comprueba la huella del certificado con el administrador." => {
            "Confirm the certificate fingerprint with the administrator."
        }
        "Revisa el usuario, el dominio y la contraseña guardada." => {
            "Check the username, domain and saved password."
        }
        "Comprueba el adaptador de FreeRDP o prueba IronRDP." => {
            "Check the FreeRDP adapter or try IronRDP."
        }
        "Comprueba el destino, las credenciales y el modo NLA." => {
            "Check the destination, credentials and NLA setting."
        }
        "Revisa el estado del servidor y vuelve a conectar." => {
            "Check the server status and reconnect."
        }
        "Filtrar por equipo, evento o motor…" => "Filter by computer, event or engine…",
        "Guardar historial local" => "Save local history",
        "Últimos 200 eventos · Hora UTC" => "Last 200 events · UTC time",
        "¿Borrar todo el historial?" => "Clear all history?",
        "No se pudo leer o guardar el historial." => "Could not read or save the history.",
        "Paleta de comandos" => "Command palette",
        "Buscar comandos, sesiones y perfiles…" => "Search commands, sessions and profiles…",
        "Ir a la sesión" => "Switch to session",
        "Abrir espacio" => "Open workspace",
        "Ejecutar" => "Run",
        "Pantalla y resolución" => "Display and resolution",
        "Pantalla y resolución · Ctrl Alt P" => "Display and resolution · Ctrl Alt P",
        "Salir de pantalla completa · F11" => "Exit full screen · F11",
        "Pantalla completa · F11" => "Full screen · F11",
        "1 sesión activa" => "1 active session",
        "Win local" => "Win local",
        "Atajos remotos" => "Remote shortcuts",
        "Teclado normal" => "Normal keyboard",
        "Teclado local" => "Local keyboard",
        "Desconectado" => "Disconnected",
        "Conectando…" => "Connecting…",
        "Desconectar todas las sesiones" => "Disconnect all sessions",
        "Arrastra para intercambiar posiciones. Haz clic para ampliar." => {
            "Drag to swap positions. Click to expand."
        }
        "Suelta sobre otro panel para intercambiar posiciones" => {
            "Drop on another pane to swap positions"
        }
        "Intercambiar" => "Swap",
        "Las conexiones cambiaron. Guarda la distribución con otro nombre o actualiza el espacio original." => {
            "The connections changed. Save the layout under a new name or update the original workspace."
        }
        "Ampliar sesión" => "Expand session",
        "Buscar equipos · Ctrl + K" => "Search computers · Ctrl + K",
        "Sin equipos guardados" => "No saved computers",
        "Crea una conexión o importa tus perfiles RDP." => {
            "Create a connection or import your RDP profiles."
        }
        "Importar" => "Import",
        "Comprobar estado" => "Check status",
        "No hay equipos que coincidan." => "No matching computers.",
        "Equipo" => "Computer",
        "Dirección" => "Address",
        "Motor" => "Engine",
        "Seguridad" => "Security",
        "Estado" => "Status",
        "Favorito" => "Favorite",
        "Crear carpeta" => "Create folder",
        "Nombre de la carpeta" => "Folder name",
        "Catálogo JSON" => "JSON catalog",
        "Archivo RDP" => "RDP file",
        "Formato" => "Format",
        "Elige un perfil" => "Choose a profile",
        "Quitar selección" => "Clear selection",
        "Elegir todos" => "Select all",
        "Sin usuario" => "No username",
        "Archivo .rdp o .json" => ".rdp or .json file",
        "Eligiendo…" => "Choosing…",
        "Examinar…" => "Browse…",
        "Archivo de destino" => "Destination file",
        "Archivo de origen" => "Source file",
        "Exportar" => "Export",
        "1 perfil exportado" => "1 profile exported",
        "Listo" => "Done",
        "Guarda o importa un perfil para poder exportarlo." => {
            "Save or import a profile before exporting."
        }
        "Conserva los límites y los ajustes de audio y portapapeles. Excluye contraseñas, certificados, historial y permisos de micrófono." => {
            "Keeps limits, clipboard and audio settings. Excludes passwords, certificates, history and microphone permissions."
        }
        "El archivo .rdp desactiva el portapapeles si elegiste un solo sentido. Excluye contraseñas y certificados." => {
            "The .rdp file disables one-way clipboard sharing. Passwords and certificates are excluded."
        }
        "Arrastra el archivo o pega su ruta. Solo se añadirán perfiles nuevos, sin contraseñas ni certificados." => {
            "Drop the file here or paste its path. Only new profiles will be added, without passwords or certificates."
        }
        "Exportando…" => "Exporting…",
        "Revisar" => "Review",
        "Selecciona al menos un perfil." => "Select at least one profile.",
        "No se pudo exportar el archivo." => "Could not export the file.",
        "Escribe un nombre único de hasta 48 caracteres." => {
            "Enter a unique name up to 48 characters long."
        }
        "No se pudo guardar la carpeta." => "Could not save the folder.",
        "No se pudo guardar el catálogo." => "Could not save the catalog.",
        "Adaptativa" => "Adaptive",
        "Autoajuste" => "Fit",
        "Servidor 1:1" => "Server 1:1",
        "Estirar" => "Stretch",
        "Sin carpeta de configuración" => "No settings folder",
        "Resolución adaptada" => "Resolution adjusted",
        "El servidor no ofrece cambio dinámico." => {
            "The server does not support dynamic resolution."
        }
        "El servidor conservó su resolución. Se aplica autoajuste local." => {
            "The server kept its resolution. The desktop is scaled locally."
        }
        "No se puede modificar el catálogo de perfiles." => "Cannot modify the profile catalog.",
        "Este perfil no tiene contraseña guardada." => "This profile has no saved password.",
        "Destino inválido." => "Invalid destination.",
        "Escribe la contraseña antes de conectar." => "Enter the password before connecting.",
        "La contraseña guardada está vacía." => "The saved password is empty.",
        "La contraseña contiene caracteres no admitidos." => {
            "The password contains unsupported characters."
        }
        "Contraseña eliminada. No se pudo actualizar el catálogo." => {
            "Password removed. Could not update the catalog."
        }
        "No se pudo guardar el catálogo de perfiles." => "Could not save the profile catalog.",
        "El usuario o la contraseña contienen caracteres no admitidos." => {
            "The username or password contains unsupported characters."
        }
        "Indica usuario y contraseña para guardarlos en este equipo." => {
            "Enter a username and password to save them on this computer."
        }
        "NLA requiere usuario y contraseña." => "NLA requires a username and password.",
        "No se pudo completar la operación." => "Could not complete the operation.",
        "Contraseña eliminada de este equipo." => "Password removed from this computer.",
        "Perfil guardado. No se pudo eliminar la entrada anterior del almacén." => {
            "Profile saved. Could not remove the previous entry from the credential store."
        }
        "Perfil guardado. La contraseña está en el almacén del sistema." => {
            "Profile saved. The password is in the system credential store."
        }
        "Perfil guardado sin contraseña." => "Profile saved without a password.",
        "Indica un equipo o una IP y, si procede, el puerto." => {
            "Enter a computer name or IP address and an optional port."
        }
        "Revisa el nombre y el puerto (1 a 65535)." => "Check the host and port (1 to 65535).",
        "El equipo cerró la conexión." => "The remote computer closed the connection.",
        "El motor interrumpió la sesión." => "The engine interrupted the session.",
        "Destino RDP inválido." => "Invalid RDP destination.",
        "Revisa la configuración de IronRDP." => "Check the IronRDP settings.",
        "IronRDP no pudo solicitar la resolución." => {
            "IronRDP could not request the new resolution."
        }
        "IronRDP dejó de aceptar entrada." => "IronRDP stopped accepting input.",
        "IronRDP no pudo iniciar la sesión. Revisa destino, certificado, acceso y NLA." => {
            "IronRDP could not start the session. Check the host, certificate, credentials and NLA."
        }
        "Carpeta de perfiles no disponible." => "Profiles folder unavailable.",
        "Hay un equipo o puerto inválido en la selección." => {
            "A selected computer or port is invalid."
        }
        "Revisa el usuario del perfil." => "Check the profile username.",
        "Selecciona un solo perfil para .rdp." => "Choose a single profile for .rdp.",
        "El archivo superaría 1 MB. Selecciona menos perfiles." => {
            "The file would exceed 1 MB. Select fewer profiles."
        }
        "Indica una ruta completa con el nombre de archivo." => {
            "Enter a full path including the file name."
        }
        "El archivo ya existe. Elige otro nombre." => {
            "This file already exists. Choose another name."
        }
        "No se pudo crear el archivo. Revisa la carpeta y los permisos." => {
            "Could not create the file. Check the folder and permissions."
        }
        "No se pudo completar la exportación." => "Could not complete the export.",
        "Usa una ruta de archivo local." => "Use a local file path.",
        "Selecciona un archivo .rdp o .json." => "Choose an .rdp or .json file.",
        "No se encontró el archivo." => "File not found.",
        "No se puede abrir el archivo." => "Cannot open the file.",
        "El tamaño máximo es 1 MB." => "Maximum size is 1 MB.",
        "Archivo UTF-16 incompleto." => "Incomplete UTF-16 file.",
        "Codificación UTF-16 inválida." => "Invalid UTF-16 encoding.",
        "Puerto RDP inválido." => "Invalid RDP port.",
        "Catálogo de perfiles inválido." => "Invalid profile catalog.",
        "No hay perfiles válidos nuevos." => "No new valid profiles.",
        "No se pudo acceder al almacén de contraseñas del sistema." => {
            "Could not access the system credential store."
        }
        "No se encontró la contraseña. Escríbela de nuevo o elige Olvidar." => {
            "Password not found. Enter it again or choose Forget."
        }
        "La contraseña no tiene un tamaño válido para el almacén de Windows." => {
            "The password length is invalid for Windows Credential Manager."
        }
        "Windows no pudo confirmar el guardado de la contraseña. Vuelve a intentarlo." => {
            "Windows could not confirm that the password was saved. Try again."
        }
        "Se necesita secret-tool (libsecret) y un llavero desbloqueado." => {
            "Requires secret-tool (libsecret) and an unlocked keyring."
        }
        "No se pudo abrir el selector. Puedes pegar la ruta completa." => {
            "Could not open the file picker. Paste the full path instead."
        }
        "Catálogo de perfiles (*.json)\0*.json\0\0" => "Profile catalog (*.json)\0*.json\0\0",
        "Escritorio remoto (*.rdp)\0*.rdp\0\0" => "Remote Desktop (*.rdp)\0*.rdp\0\0",
        "Conexiones (*.rdp, *.json)\0*.rdp;*.json\0Escritorio remoto (*.rdp)\0*.rdp\0Perfiles (*.json)\0*.json\0\0" => {
            "Connections (*.rdp, *.json)\0*.rdp;*.json\0Remote Desktop (*.rdp)\0*.rdp\0Profiles (*.json)\0*.json\0\0"
        }
        "Exportar conexiones\0" => "Export connections\0",
        "Importar conexiones\0" => "Import connections\0",
        "--title=Exportar conexiones" => "--title=Export connections",
        "--title=Importar conexiones" => "--title=Import connections",
        "--file-filter=Conexiones | *.rdp *.RDP *.json *.JSON" => {
            "--file-filter=Connections | *.rdp *.RDP *.json *.JSON"
        }
        "*.rdp *.RDP *.json *.JSON|Conexiones" => "*.rdp *.RDP *.json *.JSON|Connections",
        "Texto, imágenes y archivos" => "Text, images and files",
        "Texto e imágenes. El servidor no admite archivos." => {
            "Text and images. This server does not support files."
        }
        "Archivo o ruta no admitida" => "Unsupported file or path",
        "Máximo 512 elementos o 256 MiB" => "Limit of 512 items or 256 MiB",
        "No se pudo transferir el archivo" => "Could not transfer the file",
        "Transferencia incompleta" => "Incomplete transfer",
        "Imagen no válida o demasiado grande" => "Invalid or oversized image",
        "Portapapeles no disponible" => "Clipboard unavailable",
        "El servidor no admite archivos" => "Server does not support files",
        "Lista de archivos no válida" => "Invalid file list",
        "Recibiendo archivos…" => "Receiving files…",
        "Recibiendo imagen…" => "Receiving image…",
        "Listo para pegar" => "Ready to paste",
        "Pegado rechazado" => "Paste rejected",
        "Pegado sin respuesta" => "Paste timed out",
        "Texto no válido o > 1 MB" => "Invalid text or over 1 MB",
        "Falta el adaptador de FreeRDP. Instálalo o elige IronRDP." => {
            "FreeRDP adapter missing. Install it or choose IronRDP."
        }
        "No se pudieron cargar las bibliotecas de FreeRDP." => {
            "Could not load the FreeRDP libraries."
        }
        "Actualiza el adaptador de FreeRDP." => "Update the FreeRDP adapter.",
        "Contraseña no válida." => "Invalid password.",
        "No se aceptó el certificado o está fuera de vigencia." => {
            "Certificate rejected or outside its validity period."
        }
        "FreeRDP no pudo conectar. Revisa el equipo, el puerto, las credenciales y NLA." => {
            "FreeRDP could not connect. Check the host, port, credentials and NLA."
        }
        "La sesión de FreeRDP se interrumpió." => "The FreeRDP session was interrupted.",
        "No se pudo iniciar FreeRDP." => "Could not start FreeRDP.",
        "Sin directorio local" => "No local directory",
        "No se pudo leer el registro de certificados. Verifica la huella antes de aceptar." => {
            "Could not read the certificate store. Verify the fingerprint before accepting."
        }
        "Destino sin dirección" => "Missing destination address",
        "Se modificó la huella guardada" => "The saved fingerprint changed",
        "No se pudo leer el catálogo de conexiones." => "Could not read the connection catalog.",
        "No se pudo guardar la huella. Cancela o desmarca la casilla para aceptar una sola vez." => {
            "Could not save the fingerprint. Cancel or clear the checkbox to accept it once."
        }
        "Actualización de pantalla no válida." => "Invalid screen update.",
        "Región de escritorio fuera de límites." => "Desktop region out of bounds.",
        "Se cerrarán las conexiones RDP de todas las ventanas. El estado de cada escritorio dependerá de su servidor." => {
            "RDP connections in all windows will close. Each server determines what happens to its remote desktop."
        }
        "CARPETAS" => "FOLDERS",
        "FAVORITOS" => "FAVORITES",
        "RECIENTES" => "RECENT",
        "servidor:3389" => "server:3389",
        "TLS sin NLA" => "TLS without NLA",
        "Idioma" => "Language",
        "Tema" => "Theme",
        "Claro" => "Light",
        "Oscuro" => "Dark",
        "Exportar conexiones" => "Export connections",
        "Importar conexiones" => "Import connections",
        "conexiones.json" => "connections.json",
        "conexion.rdp" => "connection.rdp",
        "El destino debe terminar en .rdp." => "The file name must end in .rdp.",
        "El destino debe terminar en .json." => "The file name must end in .json.",
        _ => source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn english_messages_and_native_file_filters() {
        assert_eq!(translate("Configuración"), "Settings");
        assert_eq!(translate("Editor-123"), "Editor-123");
        assert_eq!(
            translate("Escritorio remoto (*.rdp)\0*.rdp\0\0"),
            "Remote Desktop (*.rdp)\0*.rdp\0\0"
        );
        assert_eq!(
            translate("El equipo cerró la conexión."),
            "The remote computer closed the connection."
        );
    }
}
