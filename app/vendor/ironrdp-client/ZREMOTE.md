# Cambios en IronRDP Client para zRemoteClient

Se usa el código de `ironrdp-client` 0.3.0 de crates.io, procedente de [Devolutions/IronRDP](https://github.com/Devolutions/IronRDP/tree/de18d6d59a6f13f2d0f56f8ddd92bf0f4a6fc680/crates/ironrdp-client). Se incluyen el manifiesto normalizado, las fuentes, el README y las licencias MIT y Apache 2.0 del proyecto.

El paquete original tiene la suma SHA-256 `092b8c916870bf92e954c3aae5fbd1d75677ee2f7f199e5df62010b82fd09bf7`.

En [src/rdp.rs](src/rdp.rs), `RdpClient::without_resize_reconnect()` permite al cliente de escritorio desactivar la reconexión específica del cambio de resolución. Esta es independiente de `with_auto_reconnect`. El valor predeterminado conserva el comportamiento original que usa el laboratorio.

Cuando falta el canal de control de pantalla o vence el plazo de la solicitud, la sesión informa de la incidencia y conserva el transporte. Una solicitud que no se puede codificar se trata como rechazada. Si el servidor ya inició la reactivación del escritorio, se completa en el mismo transporte con la ruta de reactivación iniciada por el servidor.

La prueba `isolated_live_resolution_never_reconnects` usa servidores locales con y sin control de pantalla. Cada uno admite una única conexión TCP. La prueba solicita tamaños aceptados e ignorados y comprueba que siguen llegando imágenes después del plazo de ocho segundos.
