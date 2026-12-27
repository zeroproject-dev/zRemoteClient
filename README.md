<p align="center">
  <img src="app/assets/zRemoteClient-Mosaico.svg" width="72" height="72" alt="">
</p>
<h1 align="center">zRemoteClient</h1>
<p align="center">
  Cliente RDP de escritorio con pestañas independientes y mosaicos que puedes guardar.
</p>
<p align="center">
  <a href="https://dizt.zro.li/p/zero/zremoteclient"><strong>Descargar en Dizt</strong></a> ·
  <a href="https://github.com/zeroproject-dev/zRemoteClient/releases/latest">GitHub Releases</a> ·
  <a href="#compilar-desde-el-código-fuente">Compilar</a> ·
  <a href="CHANGELOG.md">Cambios</a> ·
  <a href="README.en.md">English</a>
</p>

![Espacio de trabajo de prueba con un escritorio principal y tres sesiones RDP a la derecha](docs/prototipo/espacio-trabajo.png)

## Primeros pasos

[Descarga la versión estable 0.2.0 en Dizt](https://dizt.zro.li/p/zero/zremoteclient) para Windows x64, Linux x64 o macOS con Apple Silicon. Las [sumas SHA-256](https://github.com/zeroproject-dev/zRemoteClient/releases/download/v0.2.0/SHA256SUMS) corresponden a los archivos de ambas fuentes.

1. Pulsa **Nueva conexión** e introduce el equipo y el usuario, o arrastra un archivo `.rdp` a la ventana. Antes de recordar una excepción de certificado, comprueba la huella con el administrador del equipo.
2. Pulsa **+** para abrir otro perfil. En **Mosaico**, arrastra los separadores para ajustar el tamaño o intercambia dos escritorios arrastrando la cabecera de un panel sobre el otro.
3. Pulsa **Guardar espacio de trabajo**. La próxima vez, selecciona su nombre en la barra lateral para recuperar las conexiones, las proporciones y el foco.

Para mover una sesión a otro monitor, arrastra su pestaña fuera de la ventana. Puedes devolverla con **Reintegrar** sin desconectarte.

## Controles de sesión

| Tarea | Cómo hacerlo |
| --- | --- |
| Cambiar de equipo | Haz clic dentro del escritorio. El portapapeles y, por defecto, el audio siguen al panel activo. |
| Compartir contenido | Configura por perfil el sentido de transferencia de texto, imágenes y archivos. El portapapeles es bidireccional por defecto. |
| Ajustar la imagen | En [Pantalla y resolución](docs/prototipo/resolucion-sesion.png), fija el tamaño actual o solicita otro al servidor. Si no admite cambios en vivo, usa el escalado local. |
| Controlar el tráfico | Ajusta los FPS con y sin foco y el límite de descarga por conexión. Consulta las mediciones en **Controles de sesión → Diagnóstico**. |
| Buscar una acción | Pulsa **Ctrl + Mayús + P**. **F11** alterna la pantalla completa y **Ctrl + Alt + Mayús + F12** activa o libera la captura de teclado. |

Puedes conectar directamente, a través de un túnel OpenSSH o mediante RD Gateway con FreeRDP. La interfaz está disponible en español e inglés, con [tema claro](docs/prototipo/equipos-claro-en.png) y oscuro.

## Línea de comandos

Desde la carpeta del cliente en Windows, elige una de estas formas de abrir una sesión.

```powershell
.\zRemoteClient.exe --profile "Oficina" --fullscreen
.\zRemoteClient.exe /v:pc.example.org:3389 /u:usuario
.\zRemoteClient.exe ".\oficina.rdp"
```

El ejecutable `zremoteclient` acepta los mismos argumentos en Linux y macOS. Un destino nuevo o un archivo `.rdp` abre el formulario de conexión. El cliente puede consultar una contraseña guardada en el almacén del sistema. La línea de comandos no acepta contraseñas.

## Instalación y actualizaciones

Para pasar de **0.1.0 a 0.2.0**, instala el paquete manualmente una vez. Usa una carpeta en la que puedas escribir. En Windows extrae el ZIP completo y abre `zRemoteClient.exe`. En Linux da permiso de ejecución a la AppImage. En macOS extrae la aplicación del archivo `.app.tar.gz`.

Estos paquetes se preparan sin certificados comerciales. Windows y macOS pueden mostrar advertencias o impedir la apertura. Comprueba el origen del archivo y su SHA-256 antes de abrirlo. Si tu equipo bloquea la instalación, respeta la política de seguridad del sistema.

En **Configuración → Actualizaciones** puedes elegir cuándo buscar, descargar e instalar. La aplicación verifica los paquetes con la [clave pública de Zero](app/assets/updates.pub) y espera a que cierres el cliente para instalarlos. Consulta primero Dizt y, en el canal estable, puede recurrir a GitHub Releases si falla la conexión.

## Compilar desde el código fuente

Instala [Rust estable](https://rustup.rs/) y las [dependencias de tu plataforma](CONTRIBUTING.md#build-requirements). Para probar IronRDP, abre una terminal en la raíz del proyecto desde una sesión gráfica y ejecuta el siguiente comando.

```sh
cargo run --locked --profile lab -p zremoteclient
```

Para usar también FreeRDP, los scripts compilan el adaptador con la [revisión fijada](lab/freerdp.lock).

| Plataforma | Comando | Estado |
| --- | --- | --- |
| Windows x64 | `./scripts/desktop.ps1 -Run` en PowerShell 7 | Paquete portátil en `dist/windows-x64` |
| Linux | `bash scripts/desktop.sh` | Compilación local para X11 o Wayland |
| macOS | `bash scripts/desktop.sh` | Experimental. Falta validar las sesiones en un Mac |

## Proyecto

La [aplicación](app/src/) usa Rust, Iced y wgpu. [IronRDP](https://github.com/Devolutions/IronRDP) se integra en Rust y [FreeRDP](https://github.com/FreeRDP/FreeRDP) se carga mediante un [adaptador nativo](lab/rdp/adapter.c).

[Cómo contribuir](CONTRIBUTING.md) · [Seguridad](SECURITY.md) · [Licencia Apache-2.0](LICENSE) · [Componentes de terceros](THIRD_PARTY.md)
