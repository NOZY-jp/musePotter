# M1 foundation notes (#4–#8)

## Module map

| Area | Files | Notes |
| --- | --- | --- |
| App shell / UI | `src/app.rs`, `src/main.rs`, `src/cli.rs`, `src/fonts.rs`, `src/text.rs` | egui/eframe window, Japanese system-font loading, plain-language status text, developer checks. |
| Session control | `src/session.rs` | Waiting → listening → paused state machine. Wake events never open Quick Access in the product path; auto-send is hard-disabled in M1. |
| Audio | `src/audio/{mod,queue,pipeline,capture}.rs` | `cpal` default input on a dedicated thread, bounded queue with overflow accounting, continuous stream, pre-roll + bounded utterance buffer, pause/resume/cancel/stop commands, stream dropped on stop. |
| Wake word | `src/wakeword.rs` | Rustpotter wrapper; model and personal reference share `add_asset` and the `WakeDetector` interface; disarms after one event; `pause`/`resume` for conversation. |
| Muse launcher | `src/launcher/{mod,chord,shortcuts,backend}.rs` | `shortcuts.json` parsing and candidate merging, key-chord model, manual fallback, `hatch://` opener, Windows `SendInput` key sender behind the `KeySender` trait. |
| Temporary WAV groundwork | `src/temp_audio.rs` | Per-session WAV creation, explicit finish/discard, and stale-file cleanup limited to `musepotter-*.wav` files from other runs. Not yet wired to a VAD or Muse send flow (#25). |

## Issue checklist

- **#4 app foundation / CI**
  - Single Cargo package with separated modules.
  - `.github/workflows/ci.yml` runs fmt, clippy, test, and build on Windows, macOS, and Linux.
  - Japanese font fallback is loaded from the OS in `src/fonts.rs`; `src/text.rs` holds all user-facing Japanese text and is tested for missing jargon.
- **#5 default microphone and post-wake stream**
  - `BoundedSampleQueue` drops oldest samples on overflow and counts them; worker emits an overflow event.
  - `WakeAudioPipeline` feeds detector and recorder from the same mono stream, keeps a bounded in-memory pre-roll, and starts the utterance buffer from that pre-roll without reopening the device.
  - `AudioCapture` owns the stream on its worker thread and drops it on stop/disconnect; faults map to plain-language guidance.
  - Waiting audio is never written to disk; only the in-memory utterance buffer exists for later #25 wiring.
- **#6 Rustpotter detection**
  - `WakeWordAsset::Model` and `WakeWordAsset::Reference` both load through `WakeWordDetector::add_asset`.
  - Unit tests build a synthetic reference, assert positive detection, reject silence/noise/other-tone negatives, prove one event per call until `resume`, and check pause/resume.
- **#7 MuseLauncher and Windows shortcut detection**
  - Reads only `.../Facebook.Muse_*/LocalState/shortcuts.json`, lane `lanes.quickAccess`, version 1; never writes.
  - Tests cover current shape, changed shortcut, missing file/lane, corrupt JSON, unknown version/shape, disabled values, invalid chord, multiple agreeing/conflicting packages, and refresh tracking.
  - Invalid/disabled/ambiguous states send no keys. Manual key is only used when automatic detection is unavailable; explicit disable is respected.
  - `hatch://` is the only URI opener; no private pipe is referenced anywhere.
- **#8 Quick Access standalone display/reuse**
  - `--dev-open-quick-access` opens once with the resolved key.
  - `MuseLauncher` refuses a second open while it tracks the overlay open, leaves state closed on send failure, and exposes an explicit close marking for reuse.
  - `SessionController` has no launcher reference and `open_quick_access` is never called from the wake path.

## Verification

Run in a native WSL/Ubuntu ext4 checkout (never through `/mnt`):

```bash
cargo check --locked
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo fmt --all -- --check
cargo build --locked
```

Windows target cross-check from WSL (after `rustup target add x86_64-pc-windows-gnu`):

```bash
cargo check --locked --target x86_64-pc-windows-gnu
cargo test --locked --target x86_64-pc-windows-gnu --lib
cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings
```

## Boundaries left for later milestones

- `#24`: Muse readiness notification and concurrent launch coordination are not
  implemented; capture and launch modules are independent so the session can
  later wait on both.
- `#25`: VAD-triggered WAV finalization and post-send/discard ownership are not
  wired yet. `TempRecordingStore` provides session-specific files, explicit
  discard/finish, and stale-file cleanup without touching unrelated files.
- `#15`: no automatic Enter/send; M1 keeps auto-send off in `SessionController`.
