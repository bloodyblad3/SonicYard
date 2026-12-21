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
- [ ] Implement and test the Windows SMTC adapter.

## Discord presence
- [ ] Implement and test Discord IPC framing and activity updates.

## Share button
- [ ] Add an optional HTTPS Yandex Music search button and document that exact
  track resolution is not guaranteed.

## Performance
- [ ] Build and measure binary size, idle/playback RAM and CPU on Windows.

## Audit
- [ ] Run tests, clippy, cargo-audit and cargo-deny; document risks and results.

## README
- [ ] Document setup, usage, architecture, measured performance and limitations.
