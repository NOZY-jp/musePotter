# musePotter

Cross-platform wake-word launcher for Muse using Rustpotter and egui.

## Current status: M1 foundation

This checkout contains the initial M1 foundation for the issues
[#4–#8](https://github.com/NOZY-jp/musePotter/issues/4):

- **#4** Single Rust package with separate UI, session, audio, wake-word,
  Muse-launcher, and OS backend modules, plus a three-OS CI workflow.
- **#5** Default microphone capture using `cpal`, a bounded queue shared by
  detection and recording, continuous single-stream capture after detection,
  in-memory pre-roll/utterance buffer, overflow/disconnect handling, and
  microphone release on stop.
- **#6** Rustpotter detector that loads a standard model or a personal
  reference through the same interface, prevents duplicate events for one
  call, and pauses/resumes around a conversation.
- **#7** Read-only detection of Muse's
  `%LOCALAPPDATA%\Packages\Facebook.Muse_*\LocalState\shortcuts.json`
  (`lanes.quickAccess`) with safe handling of missing, corrupt, unknown,
  disabled, invalid, and conflicting files; a user-recorded key as the only
  fallback; and a `hatch://` launch helper. No fixed shortcut is sent and the
  private named pipe is not used.
- **#8** Standalone developer check that opens Quick Access once with the
  detected key, refuses to re-toggle an already-open overlay, aborts on
  failure, and keeps the normal wake flow from opening Muse (M1 never
  auto-sends audio).

Groundwork for later milestones is present but not claimed complete:
private temporary WAV files with cleanup (`#25`), and an architecture that
keeps capture/launch independent for concurrent readiness (`#24`). Automatic
sending (`#15`), VAD timing (`#13`), bundled models (`#10`), and settings/tray
(`#17`) are intentionally not implemented yet.

**No Whisper or other local speech-to-text engine is bundled.** Waiting audio
stays in memory only; the app does not persist or transmit it.

See [`docs/m1-foundation.md`](docs/m1-foundation.md) for the module map,
verification commands, and issue checklist.

## Build and test

```bash
cargo check --locked
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo fmt --all -- --check
```

Linux builds need ALSA and X11/Wayland development packages (the CI workflow
installs them):

```bash
sudo apt-get install -y pkg-config libasound2-dev libxkbcommon-dev \
  libx11-dev libxcursor-dev libxi-dev libxrandr-dev libgl1-mesa-dev libegl1-mesa-dev
```

## Running and developer checks

```bash
# Open the UI (a wake-word asset can be supplied during development)
cargo run -- --wakeword path/to/wakeword.rpw

# Show whether Muse's shortcut was found, in plain language
cargo run -- --check-shortcut

# Standalone Quick Access check: open once with the detected shortcut
cargo run -- --dev-open-quick-access

# Open Muse through hatch://
cargo run -- --launch-muse

# Show the developer confirmation button in the UI
cargo run -- --dev
```

## User-facing language

UI strings live in `src/text.rs` and stay in plain Japanese. A unit test
rejects technical jargon such as model names, audio-processing terms, or
implementation names in those strings.

## License

Apache-2.0. See `LICENSE`.
