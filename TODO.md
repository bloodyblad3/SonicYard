# Final review checklist

## Critical

- [ ] Replace the generic Windows application icon with the transparent
  SonicYard icon, and use the white variant for the tray.
  Files: `build.rs`, `Cargo.toml`, `src/tray.rs`, `assets/`.
  Done when: the release executable embeds the multi-size icon and the tray
  loads the branded icon resource; both survive launch outside the repository.

## Important

- [ ] Add an opt-in “Run with Windows” tray toggle backed only by the per-user
  `HKCU\...\Run` value.
  Files: `src/startup.rs`, `src/tray.rs`, `src/app.rs`, `Cargo.toml`.
  Done when: default is off; enable writes a quoted current executable command
  preserving the Discord ID and selected options; disable removes only the
  SonicYard value; registry tests need no administrator privileges.
- [ ] Preserve the last Discord presence during transient SMTC read failures
  instead of treating an API error as “no player”.
  File: `src/app.rs`.
  Done when: an error sample does not clear or reset paused state, while a
  successful empty/stopped sample still clears presence; focused tests pass.
- [ ] Remove panic assumptions from production paths and report a dead artwork
  worker instead of silently retrying forever.
  Files: `src/presence.rs`, `src/cover.rs`, `src/app.rs`.
  Done when: production code contains no `unwrap`/`expect`, worker disconnection
  is logged once and stops further requests, and regression tests pass.
- [ ] Validate Discord Application IDs before composing Rich Presence or the
  Windows Run command.
  File: `src/app.rs`.
  Done when: only non-empty decimal IDs are accepted; valid and invalid inputs
  are covered by tests.
- [ ] Make repeated tray-menu invocation reliable and clean up its native icon
  and window resources on all exits.
  File: `src/tray.rs`.
  Done when: the menu opens repeatedly, the notification icon is deleted on
  exit/error, and native API errors are surfaced.

## Desirable

- [ ] Refresh final documentation with current setup, resource measurements,
  limitations, and the actual release link.
  File: `README.md`.
  Done when: all required sections use measured data and links resolve.
- [ ] Build/test on Windows, merge all required changes into `main`, remove only
  verified project-owned non-main branches, and confirm the repository state.
  Done when: the release build and checks pass on `main`; no unintended binary
  artifacts or unrelated branches remain.
