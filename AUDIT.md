# Audit

## Architecture

- Implemented layers: `domain`, `PlaybackSource`/Windows SMTC, Discord IPC
  `PresencePublisher`, app coordinator and Win32 tray/message loop.
- The domain has no platform, Discord or Yandex dependencies.
- Polling is 1.5 seconds; Discord IPC is updated only when track identity or
  play/pause state changes. The first state, including no playback, is now
  published once. No Yandex API or external image request is made.
- Runtime testing found the SMTC app identity `Яндекс Музыка.exe`; the previous
  English-only `yandex` filter excluded it. The default matcher now recognizes
  the Russian alias.
- SMTC's thumbnail is a stream, not a public URL. Per-track cover publication
  is not implemented. Track IDs are also unavailable from the selected source.
- Browser media identity is process-level; separate tabs cannot be reliably
  identified. `--source-match` is an explicit user filter, not proof the tab is
  Yandex Music.

## Quality and supply chain

- Local `cargo`, `rustc`, and `rustup` were not available in the environment.
  Windows GitHub Actions is the validation environment.
- CI run `50801930968` passed `cargo fmt --all -- --check`,
  `cargo clippy --all-targets -- -D warnings`, and `cargo test --all-targets`
  (11 tests passed).
- CI run `50797433053` passed `cargo audit`; its 48-crate lockfile scan
  reported no known vulnerabilities.
- `cargo deny check` passed advisory, ban, license, and source checks. It warns
  about two versions each of `syn` and `windows-link`; these are distinct
  transitive version requirements. The unpublished SonicYard package has no
  license expression and is excluded from dependency license checks.
- `deny.toml` allows only the encountered Apache-2.0, MIT, and Unicode-3.0
  licenses; unknown sources are denied.
- Windows release build passed. `target/release/sonicyard.exe` measured
  911,360 bytes (about 890 KiB). This is file size, not a `cargo bloat` report.

## Runtime measurements

| State | RAM | CPU |
|---|---:|---:|
| No active playback | Not measured | Not measured |
| Yandex playback, 30-second sample | 13.65–13.76 MiB working set | 0.0156 CPU-seconds total; 0.0043% of total logical-processor capacity |

Measurement was taken on the current Windows host while the Yandex Music SMTC
session reported `Playing`. The app logged a successful publish; Discord IPC
returned `READY` and accepted `SET_ACTIVITY` without an error. This verifies
the RPC exchange, not a visual screenshot of the Discord client. The no-playback
sample was not taken to avoid interrupting user playback. CPU percentage is
normalized by the host's logical processor count.

## Discord and link constraints

- The reviewed Discord RPC reference documents Windows IPC pipe naming, the
  handshake and frame opcodes. It does not publish a stable URL-scheme allowlist
  or activity-string length contract. The implementation uses one HTTPS button
  and caps display strings (128 characters) and button text (32 characters).
- Remote-image `mp:` handling is not documented as stable. A static Developer
  Portal asset cannot provide arbitrary per-track artwork.
- The share button opens a Yandex HTTPS search URL, not a track-ID URL. Discord
  rejection causes a retry without the button; exact-track sharing is not
  guaranteed.
- The unofficial Yandex API client documents reverse-engineered, undocumented
  endpoints and account-token use. This app deliberately avoids those endpoints
  and their terms/compatibility risks.
- [Yandex Music Terms of Use](https://yandex.ru/legal/music_termsofuse/) state
  that the service and its materials are for personal, non-commercial use and
  that the materials/database are protected. SonicYard does not download,
  redistribute, or proxy Yandex artwork/audio; this is a technical audit, not a
  legal opinion.
- Discord's current RPC reference describes approved-tester restrictions and
  AUTHORIZE/AUTHENTICATE commands. SonicYard currently sends the IPC handshake
  and SET_ACTIVITY only; real-client authorization and tester eligibility have
  not been verified and may block use.

Research references: [SMTC manager](https://learn.microsoft.com/en-us/uwp/api/windows.media.control.globalsystemmediatransportcontrolssessionmanager),
[SMTC media properties](https://learn.microsoft.com/en-us/uwp/api/windows.media.control.globalsystemmediatransportcontrolssession.trygetmediapropertiesasync),
[Discord RPC](https://docs.discord.com/developers/topics/rpc),
[Discord Rich Presence](https://docs.discord.com/developers/platform/rich-presence),
[Discord Rich Presence best practices](https://docs.discord.com/developers/rich-presence/best-practices),
[unofficial Yandex Music client](https://github.com/MarshalX/yandex-music-api).

## Dependencies

| Crate | Purpose | Alternative / reason |
|---|---|---|
| `windows` | SMTC and Win32 tray/message loop | Native Windows APIs; avoids a cross-platform GUI stack for this Windows-only target. |
| `serde_json` | Encode and decode Discord IPC JSON frames | Discord RPC wire format uses JSON; no extra RPC framework. |
| `tracing`, `tracing-subscriber` | Structured diagnostics and environment filter | Standard synchronous logging without a runtime. |
| `thiserror` | Typed library errors | Avoids opaque strings at adapter boundaries. |
| `anyhow` | Executable setup and startup errors | Kept outside library APIs. |

`Cargo.lock` records resolved versions. The license and source checks completed
in the CI run above; binary-size measurement is not a dependency-graph or
`cargo bloat` measurement.
