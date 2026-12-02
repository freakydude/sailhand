# Patched dependencies

Unchanged copies of crates.io releases with a small fix, wired in through `[patch.crates-io]` in the workspace
`Cargo.toml`. Each keeps its own licence files. Remove a copy and its `[patch]` line as soon as a release contains the
fix.

## android-activity 0.6.1

- Change: `AndroidApp::set_window_flags` in `src/lib.rs` takes `inner.read()` instead of `inner.write()`; the inner
  `set_window_flags` only needs `&self`.
- Why: `AndroidApp::poll_events` holds `inner.read()` while it runs its callback, and Slint handles input inside that
  callback (`i-slint-backend-android-activity` 1.19.1, `lib.rs` `poll_events` → `process_event` → `process_inputs`).
  A window flag set from an input handler, such as switching "Keep the screen on" off, then waited for its own read
  lock: the app froze and Android closed it after 5 s (ANR "Input dispatching timed out").
- Upstream: <https://github.com/rust-mobile/android-activity/issues/260>, unchanged on `main` as of 2026-12-02.
