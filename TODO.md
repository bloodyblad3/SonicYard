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
- [x] Measure release binary size in Windows CI (911,360 bytes).
- [x] Measure playback RAM and CPU on a Windows host; results are in
  `AUDIT.md`.
- [ ] Measure RAM and CPU with no active playback.

## Audit
- [x] Run format, Clippy, tests, `cargo audit`, `cargo deny`, and release build
  in Windows CI; document the results and remaining runtime limitations.

## README
- [x] Document setup, usage, architecture, measured performance and limitations.
