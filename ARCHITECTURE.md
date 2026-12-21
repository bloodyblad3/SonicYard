# Architecture

## Target and boundaries

SonicYard targets Windows 10 version 1809 and newer. It reads playback state from
Windows System Media Transport Controls (SMTC), the OS integration available to
desktop players and browsers that publish media sessions. The domain model has
no platform or Discord dependencies.

The layers are:

- `domain`: validated track metadata, playback position and state.
- `source`: an SMTC adapter behind a playback-source trait.
- `presence`: Discord IPC Rich Presence behind a publisher trait.
- `app`: configuration, polling, change detection and lifecycle.
- `main`: command-line configuration, tracing, and Windows tray entry point.

Dependencies point inward. The app coordinates adapters; domain types do not
perform I/O. Tests exercise domain formatting and the RPC frame encoder without
Windows, Discord, or network access.

## Data flow and resource policy

SMTC exposes current media properties, playback state and timeline information.
Its manager also exposes session-change events, but initially sampling the
current session every 1.5 seconds keeps the Windows adapter synchronous and
small. Discord IPC is local named-pipe I/O, not network polling. Publish only
when the track or play/pause state changes; Discord timestamps render progress
without periodic updates. Fetch a thumbnail only on a track change and retain
only the current track's metadata/image URL.

The current session is selected by Windows. SMTC source identity is used to
avoid publishing unrelated media where it can be recognized; browser-hosted
Yandex Music may identify as the browser and cannot always be distinguished
from other tabs.

## Platform and integration choices

- SMTC is the Windows-native source. It works with desktop apps and browsers
  that opt into system media controls, avoids polling Yandex services, and
  exposes media metadata and timeline. Linux/MPRIS is out of scope for this
  Windows-first implementation.
- Discord Rich Presence uses its documented local IPC pipe rather than the
  deprecated localhost WebSocket or a third-party SDK. Discord still needs to
  be running, and an Application ID is required.
- External cover URLs use Discord's `mp:` image-proxy convention only if the
  installed client accepts it; this convention is not documented as a stable
  Rich Presence asset contract. A registered Developer Portal image is the
  supported fallback, but cannot represent arbitrary per-track artwork.
- SMTC normally does not expose a Yandex track ID. The optional button opens a
  Yandex Music search URL made from artist and title; it cannot guarantee an
  exact track match. It is an HTTPS URL rather than localhost or a custom
  protocol, but Discord may still reject or suppress activity buttons.

## Dependencies

Keep the runtime synchronous. Use `windows` for SMTC and the Win32 tray/message
loop, `serde_json` for Discord's documented JSON RPC payload, and `tracing` /
`tracing-subscriber` for diagnostics. Keep domain error types in `thiserror`;
use `anyhow` only in `main`. Avoid HTTP clients, Yandex API tokens, async
runtimes and image decoders: the source supplies a URL, and no remote lookup is
needed. Each dependency's actual resolved version and feature set belongs in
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
