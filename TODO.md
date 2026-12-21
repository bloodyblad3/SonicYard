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
- [x] Measure release binary size in Windows CI (latest branch: 914,432 bytes).
- [x] Measure playback RAM and CPU on a Windows host; results are in
  `AUDIT.md`.
- [ ] Measure RAM and CPU with no active playback.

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
- [ ] Add per-track artwork. The Yandex catalog endpoint returned HTTP 451 in
  this environment and the web search page exposed no track artwork metadata.
  The reference project's fallback uploads SMTC image bytes to public hosts;
  that data-sharing path is not enabled without explicit opt-in.
- [ ] Use a canonical Yandex track URL when a reliable track match is available.
  SMTC exposes no track ID; the HTTPS search URL remains the honest fallback.
- [x] Add the activity-name regression assertion, update the audit/README, and
  pass Windows CI for this branch (run `50805309614`: format, Clippy, 11 tests,
  audit, deny, and release build all passed).
- [ ] Visually confirm the activity name in the Discord client. Discord accepted
  the RPC update, but the activity text was not exposed by the UI text query.
