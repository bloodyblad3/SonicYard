# Audit

## Architecture

- Implemented layers: `domain`, `PlaybackSource`/Windows SMTC, Discord IPC
  `PresencePublisher`, app coordinator and Win32 tray/message loop.
- The domain has no platform, Discord or Yandex dependencies.
- Polling is one second; Discord IPC is updated when track identity,
  play/pause state, or cover URL changes. While paused, timestamps are also
  refreshed once per second. The first state, including no playback, is
  published once. The default configuration makes no remote requests. With
  `--share-cover`, one bounded upload is made per current track.
- Runtime testing found the SMTC app identity `Яндекс Музыка.exe`; the previous
  English-only `yandex` filter excluded it. The default matcher recognizes the
  Russian alias. The adapter checks the current session first and then scans
  other SMTC sessions, ranking matching sessions Playing, Paused, Unknown, then
  Stopped so an idle session does not mask an active one.
- The Discord activity name is now `artist — track`; the title and artist
  remain in the `details` and `state` fields. Runtime testing confirmed the
  activity text and uploaded cover render in the Discord client.
- A named Windows mutex now prevents multiple SonicYard tray processes.
  Launching a second copy during runtime testing exited successfully without
  creating a second process.
- Discord displays a runtime when the activity has no usable timestamps. The
  first position sampled in Paused state is cached per track and held until
  resume, track change, or session loss. Paused updates keep `start` and `end`
  timestamps, rebased to that cached position once per second. The activity
  `name`, `details`, and `state` stay identical across Playing and Paused; no
  pause glyph or timecode is appended to the text. Live testing confirmed the
  activity, cover, and fixed position when the activity card is reopened. An
  already-open Discord activity card nevertheless continues advancing its
  displayed time, although SMTC remains at `285714 ms` and the app keeps
  sending timestamps for that same position. Discord RPC has no documented
  paused flag; no supported way to force an already-open card to redraw has
  been verified. This client-side display behavior remains unresolved.
- Only app identities containing both Yandex and Music in English or Russian
  are eligible. Arbitrary `--source-match` was removed because browser SMTC
  identifies the browser process, not its tab URL; selecting Chrome/Edge could
  publish a YouTube video. Ordinary browser tabs are intentionally ignored.
- `Stopped`, `Unknown`, and missing SMTC sessions clear Discord activity on the
  next one-second sample. A `Paused` session remains eligible and retains its
  last position; the previous 60-second stopped-track retention was removed.
- `--share-cover` is required because cover bytes are sent to the external
  public image host `imgdb.io`; without it, no uploader worker starts and
  Discord receives no cover URL. The live paused-track test with this flag
  confirmed an upload and Discord rendering. The current release was restarted
  with the flag and logged a successful artwork upload and activity update.
- The Yandex HTTPS search button is enabled by default and can be disabled with
  `--no-share-button`. Discord rejection still retries without the button.
  The tray context menu now has a GitHub item that invokes `ShellExecuteW` for
  the source repository. Client-side visual rendering and navigation were not
  independently observed.
- Per-track cover publication is opt-in via `--share-cover`. The source worker
  reads a thumbnail only for the exact current source/title/artist match; the
  uploader accepts JPEG/PNG/GIF/WebP headers up to 8 MiB and uses a bounded
  background worker. It posts once per track to `imgdb.io`, requests a
  one-hour expiry, uses HTTPS with redirects disabled and an eight-second
  timeout, and caches only the last result. Runtime testing confirmed an
  upload. If Discord rejects an optional cover URL, SonicYard retries without
  cover art. The public upload sends original bytes without decoding or
  stripping metadata; the host's actual retention policy was not independently
  verified. The first runtime attempt exposed that ureq's native TLS feature
  also requires an explicitly configured connector; this was added and the
  subsequent upload succeeded. The flag is off by default.
- Track IDs remain unavailable from SMTC.
- Yandex Music running as a normal browser tab cannot be reliably identified
  separately from YouTube or other media in that browser. It is not selected.

## Quality and supply chain

- Local `cargo`, `rustc`, and `rustup` were not available in the environment.
  Windows GitHub Actions is the validation environment.
- Latest complete Windows CI run `50834586823` passed format, Clippy, tests
  (29 passed), `cargo audit`, `cargo deny check`, and the Windows release build.
  `cargo audit` reported no advisories. `cargo deny` passed advisory, ban,
  license, and source checks, with duplicate version warnings for `syn` and
  `windows-link`. The release executable measured 1,384,960 bytes.
- `cargo deny` reports two versions each of `syn` and `windows-link`; these are
  distinct transitive version requirements. The unpublished SonicYard package
  has no license expression and is excluded from dependency license checks.
- `deny.toml` allows only the encountered Apache-2.0, MIT, and Unicode-3.0
  licenses; unknown sources are denied.
- The 1,384,960-byte result is the executable file size, not a `cargo bloat`
  report.

## Runtime measurements

| State | RAM | CPU |
|---|---:|---:|
| Current release, Yandex track paused, 30 seconds | 19.08 MiB average, 19.23 MiB max working set | 0.0625 CPU-seconds; 0.0174% of 12 logical-processor capacity |
| No matching Yandex SMTC session, previous release, 30 seconds after activity clear | 15.30 MiB working set | 0 CPU-seconds measured (below accounting resolution), 12 logical processors |
| Earlier release after status and artwork upload, 30-second sample | 19.11 MiB working set | 0.0156 CPU-seconds; 0.0043% of 12 logical-processor capacity |

The paused sample used the current Windows release executable, started with
`--share-cover`; the track was paused throughout the 30-second measurement.
The no-session sample was taken with an earlier release. CPU percentage is
normalized by the host's logical processor count. The zero CPU delta is limited
by process-accounting resolution, not proof that CPU use is mathematically
zero. The current build's no-session state was not remeasured.

## Discord and link constraints

- The reviewed Discord RPC reference documents Windows IPC pipe naming, the
  handshake and frame opcodes. It does not publish a stable URL-scheme allowlist
  or activity-string length contract. The implementation uses one HTTPS button
  and caps display strings (128 characters) and button text (32 characters).
- Remote-image `mp:` handling is not documented as stable. A static Developer
  Portal asset cannot provide arbitrary per-track artwork. The live Discord IPC
  accepted the uploaded HTTPS URL and the client displayed the track cover.
- The share button opens a Yandex HTTPS search URL, not a track-ID URL. A
  browser request returned the Yandex search page, but the live environment
  displayed a regional availability notice. Exact-track sharing is not
  guaranteed; Discord rejection causes a retry without the button.
- The unofficial Yandex API client documents reverse-engineered, undocumented
  endpoints and account-token use. This app deliberately avoids those endpoints
  and their terms/compatibility risks.
- [Yandex Music Terms of Use](https://yandex.ru/legal/music_termsofuse/) state
  that the service and its materials are for personal, non-commercial use and
  that the materials/database are protected. With explicit `--share-cover`
  opt-in, SonicYard sends the current SMTC thumbnail to an external public
  image host; this may have copyright or terms-of-use implications. This is a
  technical audit, not a legal opinion.
- Discord's current RPC reference describes approved-tester restrictions and
  AUTHORIZE/AUTHENTICATE commands. SonicYard currently sends the IPC handshake
  and SET_ACTIVITY only; real-client authorization and tester eligibility have
  not been verified and may block use.

## Cover research: [FozerG/WinYandexMusicRPC](https://github.com/FozerG/WinYandexMusicRPC)

- The reference first searches Yandex Music by title/artist, chooses a
  metadata-matching result, and uses `og_image` or `cover_uri`, expanding the
  image path to a 400x400 rendition. It caches metadata and cover lookups.
- Its fallback reads the SMTC thumbnail stream, normalizes it to JPEG at up to
  512 pixels, then uploads it to short-lived public image hosts (including
  `imgdb.io`, `Uguu`, and `Img4.you`). It uses bounded caching and avoids
  duplicate in-flight uploads. This can make Discord display dynamic art, but
  it transmits the user's currently playing artwork to external services.
- SonicYard's request to `https://api.music.yandex.net/search` returned HTTP
  451 in this environment. The Yandex web search page returned HTTP 200, but
  its returned HTML did not expose a matching result's cover metadata.
- The direct catalog path is not enabled because it is not currently
  verifiable here. The SMTC-thumbnail upload path is available only with
  explicit user opt-in because it discloses image bytes to an external host.
- The reference can resolve a candidate track by search, but this does not
  prove an exact match for every title/artist pair. SonicYard retains its HTTPS
  search link until a reliable track ID is available.

Research references: [SMTC manager](https://learn.microsoft.com/en-us/uwp/api/windows.media.control.globalsystemmediatransportcontrolssessionmanager),
[SMTC media properties](https://learn.microsoft.com/en-us/uwp/api/windows.media.control.globalsystemmediatransportcontrolssession.trygetmediapropertiesasync),
[Discord RPC](https://docs.discord.com/developers/topics/rpc),
[Discord Rich Presence](https://docs.discord.com/developers/platform/rich-presence),
[Discord Rich Presence best practices](https://docs.discord.com/developers/rich-presence/best-practices),
[unofficial Yandex Music client](https://github.com/MarshalX/yandex-music-api).

## Dependencies

| Crate | Purpose | Alternative / reason |
|---|---|---|
| `windows` | SMTC, thumbnail streams and Win32 tray/message loop | Native Windows APIs; avoids a cross-platform GUI stack for this Windows-only target. |
| `ureq` | HTTPS artwork upload, only with `--share-cover` | Synchronous, timeout-bounded client; less runtime overhead than adding an async stack. |
| `native-tls` | Explicit TLS connector for ureq on Windows | Uses the platform TLS provider; required because ureq's default TLS features are disabled. |
| `serde_json` | Encode and decode Discord IPC JSON frames | Discord RPC wire format uses JSON; no extra RPC framework. |
| `tracing`, `tracing-subscriber` | Structured diagnostics and environment filter | Standard synchronous logging without a runtime. |
| `thiserror` | Typed library errors | Avoids opaque strings at adapter boundaries. |
| `anyhow` | Executable setup and startup errors | Kept outside library APIs. |

`Cargo.lock` records resolved versions. The license and source checks completed
in the CI run above; binary-size measurement is not a dependency-graph or
`cargo bloat` measurement.
