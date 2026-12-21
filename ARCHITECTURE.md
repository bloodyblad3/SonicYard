# Architecture

## Target and boundaries

SonicYard targets Windows 10 version 1809 and newer. It reads playback state from
Windows System Media Transport Controls (SMTC), the OS integration available to
desktop players and browsers that publish media sessions. The domain model has
no platform or Discord dependencies.

The layers are:

- `domain`: track metadata, playback position and state.
- `source`: an SMTC adapter behind the `PlaybackSource` trait.
- `presence`: Discord IPC Rich Presence behind a publisher trait.
- `app`: configuration, polling, change detection and lifecycle.
- `main`: command-line configuration, tracing, and Windows tray entry point.

Dependencies point inward. The app coordinates adapters; domain types do not
perform I/O. Tests exercise domain formatting and the RPC frame encoder without
Windows, Discord, or network access.

## Data flow and resource policy

SMTC exposes current media properties, playback state and timeline information.
Its manager also exposes session-change events, but enumerating matching
sessions every 1.5 seconds keeps this first adapter synchronous and small.
Discord IPC is local named-pipe I/O, not network polling. Keep the pipe open
for the lifetime of the app and publish only when the track or play/pause state
changes; Discord timestamps render progress without periodic updates.

The adapter checks Windows' current session first, then scans the other SMTC
sessions for the configured source. A matching Playing session takes priority
over paused sessions. By default the source filter looks for `yandex` and its
Russian alias `яндекс` in the app identity; this covers localized IDs such as
`Яндекс Музыка.exe`. `--source-match` can select a browser process, but
browser-hosted Yandex Music cannot reliably be distinguished from other media
tabs. A Windows named mutex prevents a second SonicYard tray instance.
SMTC's thumbnail is a stream, not a public image URL or track ID; the current
adapter does not publish per-track artwork.

## Platform and integration choices

- SMTC is the Windows-native source. It works with desktop apps and browsers
  that opt into system media controls, avoids polling Yandex services, and
  exposes media metadata and timeline. Linux/MPRIS is out of scope for this
  Windows-first implementation.
- Discord Rich Presence uses its documented local IPC pipe rather than the
  deprecated localhost WebSocket or a third-party SDK. Discord still needs to
  be running, and an Application ID is required.
- The activity name is set to `artist — track`; title and artist are also
  supplied in the separate `details` and `state` fields. The RPC response
  confirms Discord accepts the activity payload, but the latest visual
  rendering still needs confirmation in the Discord client.
- SMTC does not expose a Yandex track ID or artwork URL. The optional
  button opens a Yandex Music search URL made from artist and title; it cannot
  guarantee an exact track match. It is HTTPS, not localhost or a custom
  scheme. If Discord rejects the button payload, retry the status without the
  button. There is no confirmed Rich Presence URL scheme allowlist or documented
  string-size contract in the reviewed RPC reference; payload strings are
  conservatively limited in code.
- Discord Rich Presence art uses Developer Portal asset keys in its supported
  path. `mp:` remote-image handling is client-dependent and not documented as
  stable; this app does not claim per-track cover display until a supported
  source URL is available.

## Dependencies

Keep the runtime synchronous. Use `windows` for SMTC and the Win32 tray/message
loop, `serde_json` for Discord's documented JSON RPC payload, `tracing` and
`tracing-subscriber` for diagnostics, `thiserror` in library code, and `anyhow`
at the executable boundary. Avoid HTTP clients, Yandex API tokens, async
runtimes and image decoders: this implementation makes no Yandex API calls.
Each dependency's actual resolved version and feature set belongs in
`Cargo.lock` and `AUDIT.md`.

## Release profile

Use optimized code, thin LTO, one codegen unit, stripped symbols and aborting
panics, subject to successful Windows builds. Binary size and working-set / CPU
measurements must be measured on a Windows machine; no performance claim is
made from compiler flags alone.

## Research references

- [SMTC session manager](https://learn.microsoft.com/en-us/uwp/api/windows.media.control.globalsystemmediatransportcontrolssessionmanager)
- [SMTC current-session change event](https://learn.microsoft.com/en-us/uwp/api/windows.media.control.globalsystemmediatransportcontrolssessionmanager.currentsessionchanged)
- [SMTC playback info](https://learn.microsoft.com/en-us/uwp/api/windows.media.control.globalsystemmediatransportcontrolssession.getplaybackinfo)
- [Discord RPC over IPC](https://docs.discord.com/developers/topics/rpc)
- [Unofficial Yandex Music API client](https://github.com/MarshalX/yandex-music-api)
