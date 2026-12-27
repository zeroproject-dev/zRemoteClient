# IronRDP native audio backends

Native audio backends used by IronRDP clients, built on [CPAL].

## Local changes in zRemoteClient

Based on version 0.10.0 from crates.io. The worker binds a `route::Route` to each connection.
The device callback discards buffered samples on focus changes. Server volume messages
affect only the stream that received them. The optional `loopback-test` feature provides
a memory sink and counters for the isolated client tests. Opus is opt-in in this build.

## Features

- **Playback (default path)**: `cpal::RdpsndBackend` implements the RDPSND client handler for the
  static and dynamic audio output channels ([MS-RDPEA]).
  It decodes PCM, G.711, IMA and Microsoft ADPCM, GSM 6.10, Opus (`opus` feature) and, on Windows, AAC through
  Media Foundation (`aac` feature), and plays through a jitter buffer with a configurable latency
  target. It reports the buffered and device latency for Wave Confirm timing, follows the system
  default device unless a device is selected, and applies software volume to each stream separately.
- **`capture`**: `RdpeaiCaptureBackend` implements the MS-RDPEAI `RdpeaiCaptureHandler` for the
  `AUDIO_INPUT` dynamic channel. It tries the requested recording layout first, then the
  selected microphone’s native layout. The backend converts samples to the negotiated
  rate and channel count before encoding PCM, G.711 or ADPCM. A format switch keeps the
  device open. Conversion supports 1–8 interleaved channels and 4–192 kHz. Multichannel
  audio keeps its lane order. Mono output uses the average of the input channels.
- **`endpoints`**: the local endpoints of audio endpoint redirection ([`ironrdp-rdpaudio`](https://github.com/Devolutions/IronRDP/tree/de18d6d59a6f13f2d0f56f8ddd92bf0f4a6fc680/crates/ironrdp-rdpaudio)):
  the playback and capture device lists the server sees, and backends that switch to the device the server selects.

`list_devices` enumerates the output and input devices; `DeviceSelector` picks one by ID or name.

The capture backend lives behind a feature flag so playback-only consumers do not
depend on the AUDIO_INPUT protocol crate.

This crate is part of the [IronRDP] project.

[CPAL]: https://github.com/rustaudio/cpal
[IronRDP]: https://github.com/Devolutions/IronRDP
[MS-RDPEA]: https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpea/
