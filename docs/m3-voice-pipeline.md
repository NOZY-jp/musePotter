# M3 hands-free voice pipeline (#13–#16, #24, #25)

## Pipeline

1. Wake detection disarms the detector and starts the post-wake utterance
   recorder and the voice activity detector on the same mono samples. The
   triggering wake frame is not part of the utterance.
2. While the utterance is recorded, `MusePreparation` checks whether Muse is
   already running (including tray-resident). If it is, no launch is sent;
   otherwise `hatch://` is opened once and readiness is reported only after
   the process is observed, or as an explicit timeout/failure.
3. VAD uses 6 s to wait for speech onset, 1.5 s trailing silence, and a 60 s
   maximum. Silence, steady noise, short clicks, no-speech timeout, maximum
   length, cancel, and audio faults never finalize a WAV.
4. On VAD completion the utterance is written to a session-specific private
   temp WAV (mono 16-bit at the capture rate). The WAV is created only at
   confirmation, never for waiting audio or failed sessions.
5. Once both the utterance and Muse readiness are ready, the flow
   opens or reuses Quick Access, then runs the separate attachment module
   (`src/attach.rs`): snapshot clipboard, write one `CF_HDROP` WAV, send
   `Ctrl+V`, verify the target still has only this WAV, and restore the
   clipboard only if it still owns the clipboard sequence. A new user copy or
   unsafe snapshot aborts before Enter and is never overwritten.
6. On the next tick, after a fresh target/attachment check, Enter is sent
   exactly once. An error/uncertain send result is never retried. After a
   successful send the session returns to waiting, Quick Access is reused
   without re-toggling, and detection is resumed.
7. The temporary WAV is retained for a post-send retention window (default
   30 s) before deletion. Cancel before paste deletes it immediately; an
   unverified attachment may remain and is reported explicitly while its file
   is retained and later cleaned. Startup cleanup removes orphaned files from
   dead processes immediately and old files from live processes only past the
   age limit.

## Module map

| Area | Files |
| --- | --- |
| VAD | `src/audio/vad.rs` |
| Single-stream pipeline / capture | `src/audio/{pipeline,capture,mod}.rs` |
| Temporary WAV ownership | `src/temp_audio.rs` |
| Clipboard / paste / target verification | `src/attach.rs` |
| Muse readiness and `hatch://` coordination | `src/launcher/presence.rs` |
| Single-session flow and statuses | `src/flow.rs` |
| UI / plain-language text | `src/app.rs`, `src/text.rs` |
| CLI developer switch | `src/cli.rs` |

## Safety decisions

- **Automatic sending is opt-in.** `FlowConfig::auto_send` defaults to off and
  the app enables it only with `--dev-auto-send` for verification, matching
  #15's requirement not to enable general-use auto-send before #16 is
  verified. Without it the flow stops before opening or pasting.
- **The Windows target probe verifies through UI Automation and fails
  closed.** It checks that the foreground window still belongs to Muse, reads
  the Quick Access accessibility tree, and accepts only one focused, enabled,
  empty Edit input with no existing attachment. After `Ctrl+V` it accepts only
  when our exact WAV file name is visibly attached and no other attachment
  indicator is present; immediately before Enter the same check is repeated.
  Missing/ambiguous focus, unreadable values, too many elements, an existing
  draft, or an unreadable accessibility tree all return `Unknown`/not-ready
  and stop before input is sent. The pure evaluation logic has unit tests on
  every CI target, and the full attach/verify/send path is exercised by
  deterministic mock-probe tests on all targets.
- **Zero input to other applications.** Paste and Enter are sent only while
  the captured target is still the verified Muse target. On focus move, only
  the Muse shortcut was used earlier; no paste/Enter is sent. Closing the
  overlay after an abort also requires the foreground target to be Muse.
- **No audio content in logs.** Audio samples and utterance contents are
  never logged or persisted outside the temporary WAV lifecycle.

## Review fixes from PR #26 / #27 included

- Capture worker now calls `push_interleaved`, downmixing stereo/multichannel
  device input to mono before detection, recording, and VAD; detector setup
  uses `channels: 1`. Pops and queue capacity are rounded to whole interleaved
  frames and the pipeline carries a partial frame across calls, so 3/5/6/7
  channel devices never drop or shift samples. Tests cover 3/5/6/7-channel
  arbitrary chunk boundaries and size alignment.
- Shortcut parsing accepts modifier boundaries followed by digits
  (`ctrlAlt1`, `ctrlShift2`) with tests.
- Wake-word setup read/detector/asset failures are shown in the UI in plain
  language instead of being silently ignored.
- User-facing strings from the CLI/help/main paths moved into `src/text.rs`
  and included in the jargon and Japanese-text tests.
- Temporary-file process liveness uses `kill(pid, 0)` on macOS/BSD and treats
  `ERROR_ACCESS_DENIED` from `OpenProcess` on Windows as alive.
- Clipboard snapshots explicitly reject `CF_DSP*`/owner-display/private/GDI
  formats, and a failed snapshot restore after `write_file` failure is reported
  as `ClipboardFailed` instead of being silently ignored.

## Verification (WSL Ubuntu 26.04 native ext4)

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo check --locked --target x86_64-pc-windows-gnu
cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings
cargo test --locked --target x86_64-pc-windows-gnu --lib
```

The local WSL environment has no `pkg-config`/`libasound2-dev`, so local
commands use a temporary pkg-config shim pointing at the installed
`libasound.so.2` (the same constraint noted in PR #26); CI installs the real
development packages.

## Remaining real-device checks

- Real microphone/VAD tuning with live speech and room noise.
- Real Muse Quick Access field/attachment verification with the UI Automation
  probe, clipboard round-trip, and post-send deletion timing on Windows.
- Enabling general-use automatic sending after #16 verification.

See [`windows-real-machine-verification.md`](windows-real-machine-verification.md)
for the complete beginner-friendly Windows procedure (#19/#20).
