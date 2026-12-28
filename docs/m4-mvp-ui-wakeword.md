# Windows MVP: first-run UI, personal wake word, settings, tray (#11, #12, #17, #18)

This milestone adds the beginner-facing Muse-styled shell on top of the M3
voice pipeline. The visual values and copy follow `docs/ui-muse-reference.md`
and `memory/product-principles.md`: no audio-processing jargon in the UI,
two choices on first run, and zero setup required for the default slot.

## Module map

| Area | Files | Notes |
| --- | --- | --- |
| First-run / change-wake-word flow | `src/onboarding.rs` | Choice → recording → trial state machine with no reference to the Muse flow or launcher, so registration and trial calls cannot attach or send audio. |
| Personal recordings and profile storage | `src/wakeword_profile.rs` | 3–8 valid takes, quality/level checks, in-memory WAV buffers, detection-only `.rpw` save/load/delete. |
| Preferences | `src/settings.rs` | Atomic save, rollback on failed save, simple microphone/sensitivity/send/startup choices. |
| Microphone clip recording and device choice | `src/audio/capture.rs` | Short fixed-length clip capture for registration; device selection for capture and clips. |
| Muse-style widgets and palette | `src/ui.rs` | Dark/light palette from the reference, 44-pt buttons, 40×24 switch, status icons, waveform, slide/fade transitions. |
| Tray status model and Windows tray | `src/tray.rs` | Plain-language status line, state menu (status, pause/resume, settings, quit), Windows notification icon and menu; no-op on other CI targets. |
| App screens | `src/app.rs` | First-run, recording, trial, main status card, settings window, shortcut capture fallback. |
| User-facing copy | `src/text.rs` | All new copy is in `all_user_strings()` and checked for jargon and Japanese text. |
| Start-at-login entry | `src/autostart.rs` | Writes/removes only the app's own startup entry when the setting changes. |

## #11 personal wake word

- **Choice of slot.** `WakeWordChoice::Default` is the `Hey Muse` slot;
  `WakeWordChoice::Custom` uses the saved personal detection data. The default
  slot loads an explicit `--wakeword` development asset if supplied, otherwise
  `hey-muse.rpw` in the app config directory. The standard trained asset itself
  is the deliverable of #10; until it is present the default slot shows plain
  guidance and offers recording a personal call instead of silently failing.
- **3–8 valid takes.** Rejected takes are never counted. Each take is checked
  for short duration, too quiet, clipping/too loud, and steady background
  noise; the UI shows the reason and the level/waveform. At 8 accepted takes
  "もう1回録る" is hidden; at 3 or more "試してみる" becomes available.
- **Trial without sending.** Trial mode runs the detector against the pending
  personal data and routes wake events only to the setup state machine. No
  `VoiceFlow`/attachment code is reachable from onboarding or trial. Only
  after "聞き取れました" and "使い始める" is the detection data committed.
- **Original audio discarded.** Accepted takes stay as in-memory WAV buffers
  only long enough to build the reference and are then dropped. The profile
  directory receives only `custom-wakeword.rpw` (detection features);
  `settings.json` lives beside it. Nothing writes a registration WAV to disk;
  startup cleanup only handles the separate temporary utterance WAVs from #25.
- **Re-record / cancel / delete.** Re-recording keeps the previous saved
  detection data until the new trial is committed; abandoning restores the
  previous slot and audio immediately. A missed custom trial returns to
  recording with the accepted takes still in memory. Delete asks
  `「Hey Muse」に戻しますか？` and removes only the app's custom file.
- **Save failure.** A failed profile or settings save restores the previous
  saved file/value and shows the error on the same row/screen.

## #12, #17, #18 first run, settings, tray and recovery

- **First run.** Width-440 centered column: 152×96 waveform illustration,
  `どう呼びかけますか？`, the reference explainer, and the two full-width
  choices. Both routes show `ここでは声をMuseに送りません` during trial and
  require `使い始める` before normal processing starts.
- **Settings window.** Width 520, scrollable single column, rows at least 56
  high with the control wrapping below the label when narrow:
  - 呼びかけ — current slot, 変更する / 試してみる, and 録り直す / 削除する only
    for a personal recording.
  - 聞き取り — microphone (`パソコンの設定に合わせる` first) and
    `反応のしやすさ` (控えめ / ふつう / 敏感).
  - 送信 — `話し終わったら自動で送る`; when off the delay row is hidden and
    `「送る」を押すまで送りません` is shown. When on, the wait before sending is
    applied by the flow (`FlowStage::WaitingToSend` + countdown).
  - 起動 — `パソコンを起動したときに使う`.
  - A shortcut re-capture row appears only when Muse's shortcut was not found
    automatically; an explicit disable in Muse is respected and never
    overridden.
- **Persistence and rollback.** Each change replaces the file atomically
  (Windows `MoveFileExW` with replace/write-through, never delete-then-rename);
  a failed save keeps the old file, restores the in-memory value, and shows
  the error under that row. A failed custom wake-word commit restores the
  previous backup. Microphone and sensitivity changes restart the detector;
  auto-send and delay update the live flow. Starting a wake-word change or
  trial aborts any active flow session (cleaning up its temporary audio and
  attachment) before setup takes over.
- **Tray / status.** The status card uses the 364-wide, 96-min-height surface
  rules with a 28-pt-style microphone mark, text and one primary action.
  Pausing releases the microphone, and settings or wake-word changes while
  paused keep it closed until the user resumes. On Windows the tray icon is
  drawn from the current status (plain microphone mark, two-line pause mark,
  orange `!` attention badge, red `×` error badge with a dimmer base) and its
  tooltip carries the plain-language status; closing the window hides it to
  the tray while keeping wake detection alive; the tray menu opens the
  window, pauses/resumes, opens settings, or quits. Other platforms keep the
  same status card and model without a native tray icon.
- **Failure guidance.** Permission denied, missing microphone, Muse launch
  failure/timeout, target/draft/clipboard conflicts, and uncertain send are
  distinct plain-language states; the uncertain-send state never retries.
- **Motion.** Hover 100 ms, press 70 ms, switch 140 ms/16 pt travel, screen
  enter 160 ms from 6/4 pt, and actual-level recording waveform capped at
  30 fps. Setting the egui animation time to zero switches states immediately
  and stops the waveform animation.

## Verification

Run in a native WSL/Ubuntu ext4 checkout (never `/mnt`):

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo check --locked --target x86_64-pc-windows-gnu
cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings
cargo test --locked --target x86_64-pc-windows-gnu --lib
```

The local WSL environment uses the same temporary pkg-config shim noted in
`docs/m3-voice-pipeline.md`; CI installs the real Linux development packages.

## Remaining real-device checks

- Standard `Hey Muse` trained asset (#10) and its first-run trial on real
  speech.
- Live microphone registration/quality thresholds on real voices, and Windows
  tray icon/menu interaction with Explorer running.
- Windows 100/150/200% and light/dark screenshots against the reference crops,
  plus sleep/resume and microphone release on pause (#17/#19/#20).

Follow [`windows-real-machine-verification.md`](windows-real-machine-verification.md)
for the complete beginner-friendly Windows checklist and result tables.
