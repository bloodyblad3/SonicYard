# Checklist

## Initialization
- [x] Check SonicYard name in crates.io and GitHub.
- [x] Initialize Git and add Rust/secret exclusions.
- [x] Create private GitHub repository and push the initial commit.

## Research
- [x] Verify Windows SMTC access and event availability.
- [x] Verify Discord local IPC Rich Presence handshake and constraints.
- [x] Assess Yandex track-ID, cover, and share-link limitations.

## Architecture
- [x] Record layer boundaries, platform choice, dependency rationale, and
  resource policy in `ARCHITECTURE.md`.

## Playback source
- [x] Implement the Windows SMTC adapter and verify it against a live
  `Яндекс Музыка.exe` SMTC session; recognize its localized app ID.

## Discord presence
- [x] Implement Discord IPC framing and activity updates; unit tests cover
  frame parsing and activity serialization.

## Share button
- [x] Add an optional HTTPS Yandex Music search button and document that exact
  track resolution is not guaranteed.

## Performance
- [x] Measure release binary size in Windows CI (latest branch: 1,381,888 bytes).
- [x] Measure playback RAM and CPU on a Windows host; results are in
  `AUDIT.md`.
- [x] Measure RAM and CPU with no active SMTC session; final-release sample is
  recorded in `AUDIT.md`.

## Audit
- [x] Run format, Clippy, tests, `cargo audit`, `cargo deny`, and release build
  in Windows CI; document the results and remaining runtime limitations.

## README
- [x] Document setup, usage, architecture, measured performance and limitations.

## Second review: open problems
- [x] Inspect `FozerG/WinYandexMusicRPC`: catalog search returns a track's
  `cover_uri`; the fallback reads and normalizes the SMTC thumbnail, then
  uploads it to short-lived public image hosts. The reference caches results
  and runs lookup/upload outside its media polling loop.
- [x] Set the Discord activity name to `artist — track`; keep title and artist
  in the separate details/state fields.
- [x] Search all matching SMTC sessions, preferring a matching Playing session
  over a paused current session.
- [x] Guard startup with a Windows named mutex so only one tray instance runs.
- [x] Add per-track artwork as explicit opt-in via `--share-cover`. Read the
  exact current SMTC thumbnail on a bounded worker, validate size and image
  header, upload once per track to `imgdb.io`, and fall back without art if
  Discord rejects the URL. Runtime testing confirmed upload and RPC acceptance.
- [ ] Use a canonical Yandex track URL when a reliable track match is available.
  SMTC exposes no track ID; the HTTPS search URL remains the honest fallback.
- [x] Add activity-name and cover-fallback regression tests; update the audit
  and README. Windows CI run `50809422857` passed format, Clippy, 17 tests,
  audit, deny, and release build.
- [ ] Visually confirm the activity name in the Discord client. Discord accepted
  the RPC update, but the activity text was not exposed by the UI text query.

## Third review: pause, stop, sharing and tray
- [x] Reproduce SMTC `Playing`, `Paused`, `Stopped`, and missing-session
  transitions; identify why Discord falls back to app runtime on pause.
- [x] Keep the paused SMTC position and active Rich Presence until playback
  resumes or the source changes.
- [x] Clear the Discord activity immediately after SMTC reports Stopped,
  Unknown, or no eligible session.
- [x] Repair the optional “Слушать вместе” button and verify its HTTPS target
  and Discord acceptance.
- [x] Add a tray-menu GitHub item that opens the SonicYard source repository.
- [x] Add focused regression tests, run Windows CI, verify runtime transitions,
  update README and AUDIT, and measure final release size.

## Fourth review: paused timestamp and missing artwork
- [x] Reproduce the paused RPC fallback and verify Discord accepts an empty
  `timestamps` object over live IPC. Visual confirmation that the app-runtime
  timer is absent is still outstanding.
- [x] Replace the textual pause label with a pause glyph while keeping the
  frozen position and duration visible.
- [x] Add regression tests for paused/stopped timestamp clearing and pause-glyph
  formatting; Windows CI run `50822148137` passed all 27 tests, formatting,
  Clippy, `cargo audit`, `cargo deny`, and the release build.
- [x] Deploy the validated release executable with `--share-cover`; confirmed
  only one SonicYard process is running.
- [ ] Verify cover retention across pause/resume on a live Yandex track. No
  Yandex Music process or active SMTC session was available during this run.
- [ ] Visually verify the paused activity in Discord, including the frozen
  timecode and absence of an application-runtime timer.

## Fifth review: paused progress and Yandex-only metadata
- [x] Reproduce the supplied paused layout in Discord and verify the activity
  text, cover and lack of an application-runtime line. The live capture
  exposed a timestamp that drifted while paused.
- [x] Cache the first paused position per track and hold it until playback
  resumes, the track changes, or the SMTC session disappears.
- [x] Keep the activity name, title, artist and cover unchanged during pause;
  remove the pause glyph and refresh timestamps from the cached position.
- [x] Clear Discord RPC on stopped, unknown, or missing sessions; only an
  explicitly paused track remains eligible.
- [x] Reject generic browser SMTC sessions to prevent YouTube metadata from
  being selected; document the browser-tab limitation.
- [x] Add focused tests for frozen position, reset conditions, timestamp
  refresh, immediate clear, source filtering and cover-cache track changes.
- [x] Run formatting, Clippy, tests, audit, deny and Windows release CI; install
  that build, confirm the paused track, artwork upload and re-opened activity
  time, and record results in README and AUDIT. Latest run:
  `50834586823` (29 tests passed); paused 30-second runtime measurement is
  recorded in `AUDIT.md`.
- [ ] Find a supported way for an already-open Discord activity card to apply
  the refreshed paused timestamps. Live RPC updates and a fixed SMTC position
  did not stop the open card's displayed time from advancing; do not claim this
  UI behavior is fixed without a successful client test.
