# musePotter

Cross-platform wake-word launcher for Muse using Rustpotter and egui.

## Current status: M4 Windows MVP UI and personal wake word

This checkout builds on the M1 foundation (#4–#8) and M3 hands-free voice
pipeline (#13–#16, #24, #25) with the beginner-friendly first-run/settings UI
and personal wake-word registration (#11, #12, #17, #18):

- **#11** Personal wake word from 3–8 short recordings with quiet/clipping/
  noise/short feedback, trial before commit, save/reload/re-record/delete,
  and detection-only storage (original recordings stay in memory).
- **#12** First-run two-choice screen between the `Hey Muse` slot and a
  personal recording; trial calls never attach to or send to Muse.
- **#17** Muse-styled settings (microphone, sensitivity, auto-send wait,
  start at login), window-close-to-tray resident mode on Windows, and pause
  that releases the microphone.
- **#18** Plain-language recovery states for microphone permission/absence,
  Muse launch/attach failures, and uncertain sends, plus an automatic
  shortcut re-capture fallback only when auto-detection fails.
- **Windows probe and tray status** The Windows `SystemTargetProbe` now uses
  UI Automation to verify Muse Quick Access's input box is focused, empty,
  and has no existing attachment before pasting, and verifies our WAV after
  paste before Enter; anything ambiguous or unreadable fails closed. The
  Windows tray icon reflects the current state (microphone mark, pause mark,
  orange `!` attention badge, red `×` error badge) instead of using a generic
  system icon.

The rest of this section describes the earlier M3 pipeline:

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

See [`docs/m4-mvp-ui-wakeword.md`](docs/m4-mvp-ui-wakeword.md) for the M4
module map, UI/settings behavior, and remaining device checks,
[`docs/windows-real-machine-verification.md`](docs/windows-real-machine-verification.md)
for the step-by-step real Windows verification guide (#19/#20),
[`docs/ui-muse-reference.md`](docs/ui-muse-reference.md) for the Muse visual
reference, [`docs/m3-voice-pipeline.md`](docs/m3-voice-pipeline.md) for the M3
pipeline, and [`docs/m1-foundation.md`](docs/m1-foundation.md) for the M1
foundation.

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

## Windows real-machine verification (#19 / #20)

Before calling the Windows MVP verified, follow the beginner-friendly
checklist in [`docs/windows-real-machine-verification.md`](docs/windows-real-machine-verification.md).
It covers the clean start, both wake-word choices, Muse already running and
Muse closed, WAV-only sending and reply in Quick Access, tray/pause behavior,
detection and false-wake counts, latency, temporary WAV cleanup, clipboard
preservation, failure/fail-closed states, uninstall steps, and license notes.

Key expectations while testing:

- Automatic sending is opt-in. Turn on `話し終わったら自動で送る` in Settings
  or run with `--dev-auto-send` for the full send checks; the default is not
  hands-free.
- The app only sends a WAV through Quick Access (`Ctrl+V` then one Enter).
  If Muse's UI cannot be read or is ambiguous, it stops and asks you to
  finish manually; record that as a manual step.
- The standard `Hey Muse` model (#10) is not bundled yet. Use
  `--wakeword <file.rpw>` (or `hey-muse.rpw` in `%APPDATA%\musePotter`), or
  test the personal wake-word path by recording your own call sign.
- Tested Muse version: record `Get-AppxPackage Facebook.Muse` before testing.
  The current verification baseline is `7.19.0.0`.

## User-facing language

UI strings live in `src/text.rs` and stay in plain Japanese. A unit test
rejects technical jargon such as model names, audio-processing terms, or
implementation names in those strings, including the new onboarding,
recording feedback, settings, and tray copy.

## License

Apache-2.0. See `LICENSE`.

## Font

The UI bundles **Noto Sans JP Regular** (`assets/fonts/NotoSansJP-Regular.otf`,
from the Noto CJK project, Copyright © 2014-2021 Adobe
(http://www.adobe.com/)) so Japanese and Latin text render with the same
clean Regular weight on Windows, macOS, and Linux. It is licensed under the
SIL Open Font License 1.1; see `assets/fonts/NotoSansJP-LICENSE.txt`.
