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
sessions every second keeps this first adapter synchronous and small. Discord
IPC is local named-pipe I/O, not network polling. Keep the pipe open for the
lifetime of the app and publish on track, state, or cover changes. On the first
paused sample, cache that track's position and keep it fixed until playback
resumes, the track changes, or the session disappears. Re-send timestamps once
per second, rebased to that cached position. Reopening the Discord activity
card showed the cached position, but an already-open card continued advancing
its displayed time during live testing. RPC has no documented paused field, and
a supported way to force an open card to redraw has not been verified. Track
name, title, and artist remain unchanged during pause. A stopped track or
missing eligible session clears the activity immediately. A tray menu exposes
the repository link and Exit.

The adapter checks Windows' current session first, then scans other SMTC
sessions whose app identity contains both `yandex`/`яндекс` and
`music`/`музык`. Matching sessions are ranked Playing, Paused, Unknown, then
Stopped so an idle Yandex Music session cannot mask an active one. Generic
browser process identities are rejected: SMTC does not reveal the originating
website, so a browser filter could publish YouTube instead of Yandex Music.
Ordinary browser tabs are therefore not supported; an installed Yandex Music
app/PWA must expose a Yandex Music-specific app identity. A Windows named mutex
prevents a second SonicYard tray instance.
SMTC's thumbnail is a stream, not a public image URL or track ID; the current
adapter does not publish per-track artwork unless `--share-cover` is explicitly
enabled. In that mode a dedicated worker reads the thumbnail only for the
current matching source/title/artist, caps it at 8 MiB, validates its image
header, and uploads it to `imgdb.io` with a one-hour requested TTL. One pending
job and one cached result bound work and memory. The HTTPS request has an
eight-second timeout and does not follow redirects. Uploads are public; the
original image bytes are not re-encoded, so embedded metadata is not stripped.

## Platform and integration choices

- SMTC is the Windows-native source. It works with desktop apps and browsers
  that opt into system media controls, avoids polling Yandex services, and
  exposes media metadata and timeline. Linux/MPRIS is out of scope for this
  Windows-first implementation.
- Discord Rich Presence uses its documented local IPC pipe rather than the
  deprecated localhost WebSocket or a third-party SDK. Discord still needs to
  be running, and an Application ID is required.
- The activity name is set to `artist — track`; title and artist are also
  supplied in the separate `details` and `state` fields. Pause does not add
  glyphs or timecode text to those fields.
- Per-track artwork is opt-in. A synchronous `ureq` client using Windows'
  native TLS runs only in the dedicated artwork thread; no image library or
  async runtime is added. Only `imgdb.io` is used to limit external recipients.
- SMTC does not expose a Yandex track ID or artwork URL. The enabled-by-default
  button opens a Yandex Music search URL made from artist and title; it cannot
  guarantee an exact track match. `--no-share-button` disables it. It is HTTPS,
  not localhost or a custom scheme. If Discord rejects the optional button or
  cover, retry the status
  without that feature. There is no confirmed Rich Presence URL scheme allowlist
  or documented string-size contract in the reviewed RPC reference; payload
  strings are conservatively limited in code.
- Discord Rich Presence art uses Developer Portal asset keys in its supported
  path. The app submits the uploaded HTTPS URL as `large_image`; Discord
  accepted the activity, but actual image rendering was not visually verified.
  `mp:` remote-image handling remains undocumented and client-dependent.

## Dependencies

Keep the runtime synchronous. Use `windows` for SMTC, thumbnail streams and the
Win32 tray/message loop, `ureq` only for opt-in bounded HTTPS artwork upload,
and `native-tls` to configure the Windows TLS connector when ureq's built-in
TLS features are disabled. Use `serde_json` for Discord RPC, `tracing` and
`tracing-subscriber` for diagnostics, `thiserror` in library code, and `anyhow`
at the executable boundary. Avoid Yandex API tokens, async runtimes and image
decoders. Each dependency's actual resolved version and feature set belongs in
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
