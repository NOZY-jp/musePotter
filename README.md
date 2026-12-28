# musePotter

Cross-platform wake-word launcher for Muse using Rustpotter and egui.

## Current status: M3 hands-free voice pipeline

This checkout builds on the M1 foundation (#4–#8) with the M3 voice
pipeline (#13–#16, #24, #25):

- **#13** VAD starts on the post-wake mono stream with 6 s speech-start wait,
  1.5 s trailing silence, and 60 s maximum; wake phrase is excluded and
  silence/noise/timeout/cancel never finalize a WAV.
- **#14** Clipboard-preserving single-file `CF_HDROP` attachment via `Ctrl+V`,
  separated from `MuseLauncher`; unsafe snapshots, user clipboard conflicts,
  existing drafts, and unverified targets abort before Enter.
- **#15** Single-session flow waits for both utterance and Muse readiness,
  opens/reuses Quick Access, re-verifies, and sends Enter once. Automatic
  sending is opt-in (`--dev-auto-send`) until real-device verification.
- **#16** Cancellation/error handling, focus-move and double-send guards,
  own-attachment cleanup with explicit residual reporting, and plain-language
  status text.
- **#24** Muse-running detection (including tray-resident), concurrent
  `hatch://` launch only when not running, observed readiness with explicit
  timeout/failure.
- **#25** Private session temp WAV creation on VAD completion, retention
  after send, safe cancel/failure cleanup, and dead-process orphan cleanup on
  next startup.

See [`docs/m3-voice-pipeline.md`](docs/m3-voice-pipeline.md) for the M3 module
map, safety decisions, and remaining real-device checks, and
[`docs/m1-foundation.md`](docs/m1-foundation.md) for the M1 foundation.

**No Whisper or other local speech-to-text engine is bundled.** Waiting audio
stays in memory only; only a VAD-confirmed utterance becomes a temporary WAV
that is removed after the session.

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

# Verification-only: enable the full attach + Enter flow (default off)
cargo run -- --wakeword path/to/wakeword.rpw --dev-auto-send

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
