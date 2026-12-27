# Security policy

## Report a vulnerability

If the repository offers **Security → Report a vulnerability**, use that private form. If the button is missing, open a public issue asking the maintainer for a private reporting channel. Keep the issue limited to the contact request. [GitHub reporting instructions](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/report-privately)

Share the affected version, operating system, RDP engine, impact and a minimal reproduction using test accounts **only in private**. Indicate whether the problem occurs in a published package or a source build.

Do not attach real credentials, signing keys, connection exports, recordings or raw network captures. Replace machine names, domains and addresses with examples.

## Before connecting

- Verify unexpected certificate fingerprints with the host administrator through an independent channel.
- Clipboard sharing is bidirectional by default. Restrict it for untrusted desktops. A shared folder can remain writable by the remote machine even after you switch tabs.
- Profile exports can reveal hosts and usernames. Screenshots and recordings are local files that can include sensitive content.
- The [update verification key](app/assets/updates.pub) is public. Private signing material must stay outside the repository.

## Informar de una vulnerabilidad

Utiliza **Security → Report a vulnerability** si aparece en GitHub. Si el botón no está disponible, abre una incidencia pública **solo para solicitar un canal privado**. Reserva los detalles del problema para ese canal.

Indica en privado la versión, el sistema, el motor RDP, el impacto y los pasos para reproducirlo con cuentas de prueba. Omite credenciales, claves, perfiles, grabaciones y capturas de tráfico reales.

Verifica las huellas de certificado por otra vía. El portapapeles es bidireccional por defecto y una carpeta compartida puede seguir admitiendo escritura aunque cambies de pestaña.
