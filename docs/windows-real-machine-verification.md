# Windows real-machine verification guide (#19, #20)

This guide is for checking Muse Potter on a real Windows desktop with Muse
installed. It covers the evaluation/privacy checks in #19 and the
clean-environment/distribution checks in #20. Follow the sections in order and
write down what you see, even when a check fails.

**Important limits of this MVP**

- Automatic sending is opt-in. By default `話し終わったら自動で送る` is off
  and the app does not paste or send anything; turn it on in Settings or start
  with `--dev-auto-send` for this verification. Do not describe the default
  configuration as hands-free.
- The app sends one WAV by putting it on the clipboard and pressing `Ctrl+V`
  in Muse's Quick Access Window, then verifies the attachment and presses
  Enter once. It does not type text and does not use Muse's microphone.
- The Windows probe reads Muse's Quick Access input through UI Automation.
  It proceeds only when it can verify that the input is focused, empty, and
  has no existing attachment. If Muse's UI changes or cannot be read, the app
  fails closed with `Muse の小窓の状態を確認できないため、自動では送信しませんでした。`
  and you finish the send by hand. Say "manual step required" for that case.
- Verified with `Facebook.Muse 7.19.0.0`. Record the version you test with;
  other Muse versions may expose a different accessibility tree.
- The standard `Hey Muse` trained model (#10) is not bundled in this
  checkout. Until it is provided, test the default slot with `--wakeword
  <file.rpw>` (or place `hey-muse.rpw` in `%APPDATA%\musePotter`), or test
  the personal wake-word path by recording your own call sign.

## 1. Prepare the test machine

Open **Windows PowerShell** and record the environment:

```powershell
Get-AppxPackage Facebook.Muse | Select-Object Name, Version
Get-Process | Where-Object { $_.ProcessName -like 'Muse*' } | Select-Object ProcessName, Id
[System.Environment]::OSVersion.VersionString
Get-CimInstance Win32_SoundDevice | Select-Object Name, Status
```

Write down the PC name, Windows version, Muse version, microphone model,
distance from mouth, room noise, and date/time.

Back up and clear this app's own data so the run starts clean. **Only remove
Muse Potter's folders; never delete Muse's own folders.**

```powershell
# Close Muse Potter first.
Rename-Item "$env:APPDATA\musePotter" "musePotter.backup" -ErrorAction SilentlyContinue
Remove-Item "$env:TEMP\muse-potter" -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Startup\musePotter.cmd" -ErrorAction SilentlyContinue
```

For a true "clean PC" run, use a fresh Windows user account instead of
renaming the folder. Make sure Muse is signed in and has been opened once
before testing.

### Build and start

Build in a native WSL Ubuntu checkout on ext4, never under `/mnt`, or build
natively with the Windows Rust toolchain.

```bash
# In WSL Ubuntu (for example ~/src/musePotter)
cargo build --locked --release --target x86_64-pc-windows-gnu
```

Copy `target/x86_64-pc-windows-gnu/release/muse-potter.exe` to a normal
Windows folder such as `%USERPROFILE%\musePotter\` and run it there. With a
native Windows Rust toolchain you can instead run:

```powershell
cd $env:USERPROFILE\musePotter
cargo build --locked --release
.\target\release\muse-potter.exe
```

Useful switches:

```powershell
.\muse-potter.exe --check-shortcut
.\muse-potter.exe --dev-open-quick-access
.\muse-potter.exe --launch-muse
.\muse-potter.exe --dev-auto-send
.\muse-potter.exe --wakeword .\hey-muse.rpw --dev-auto-send
```

## 2. First-run and settings checks (#20)

1. Launch with no existing `%APPDATA%\musePotter` and confirm the two-choice
   screen appears (`そのまま「Hey Muse」で使う` / `好きな呼び方を録音する`).
2. Both paths must show `ここでは声をMuseに送りません` during trial and must
   not attach or send anything until `使い始める`.
3. Record a personal call sign: try quiet, too short, clipping/loud, and
   background-noise takes. Confirm rejected takes are not counted and feedback
   is plain Japanese. Accept 3–8 takes, run the trial, then use it.
4. Open Settings from the tray menu (`設定`). Change microphone, sensitivity,
   send delay, automatic send, and start at login. Close and relaunch the app
   and confirm each value is kept. Confirm a failed save shows the old value
   and an error on that row (for example make the config file read-only for
   one change).
5. Turn on start at login and confirm only this file is created:
   `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup\musePotter.cmd`.
   Turn it off and confirm the file is removed.

## 3. Tray and pause checks (#17)

1. With the main window open, confirm the tray icon shows the plain
   microphone mark. Right-click it and check the order: current status,
   `一時停止`/`再開`, `設定`, separator, `終了`.
2. Close the main window with X. The window hides and wake detection stays
   alive. Click the tray icon to bring the window back.
3. Choose `一時停止`. The status changes to `一時停止中`, the microphone is
   released (Windows microphone-in-use indicator turns off), and changing
   microphone/sensitivity or wake-word settings while paused must **not**
   reopen the microphone. Choose `再開` and confirm listening returns.
4. Trigger each tray state and look at the icon itself, not only the tooltip:
   - waiting/recording/sending: microphone mark;
   - paused: two-line pause mark;
   - needs attention (for example microphone permission denied or Muse
     Quick Access has existing content): orange `!` badge;
   - error (for example Muse launch failed): red `×` badge and dimmer mark.
5. Choose `終了` and confirm the app exits and the tray icon disappears.

## 4. Detection and recording quality checks (#19)

Use the table below for each voice/session. The provisional targets are at
least 90% wake detection for Japanese and English utterances by an untrained
speaker in a quiet room, and at most one false detection per 8 hours with
everyday negative speech/noise.

| Item | Result |
| --- | --- |
| Wake phrase / model or personal | |
| Quiet-room trial count and hits | |
| Missed calls (what was happening) | |
| False detections (duration tested, what played) | |
| Room noise / fan / music condition | |
| Microphone distance and input | |
| Registration takes: accepted / rejected and reasons | |

Steps:

1. **Quiet-room detection**: say the wake phrase 10 times in Japanese and 10
   times in English (or use your personal phrase 20 times) at normal volume
   and about 30–50 cm from the microphone. Count how many start `録音中`.
2. **Miss and retry behaviour**: vary distance, soft voice, and background
   fan/music noise. Write down when the app misses, opens at the wrong moment,
   or records background speech. A miss must never send anything.
3. **False detections**: leave the app waiting with normal conversation,
   music, or TV/noise for at least 1 hour (8 hours if practical) and count
   any `録音中` without the wake phrase. Record the actual test duration.
4. **Speech start/end**: speak one short Japanese request and one short
   English request. Confirm the beginning of the request is not clipped after
   the wake phrase, silence shorter than 1.5 s does not finalize a WAV,
   steady noise does not finalize a WAV, and silence timeout/cancel never
   sends.
5. **Latency**: with Muse already running and with Muse closed, record the
   time from end of speech to sending for at least 5 tries each. Also note
   the send delay setting (default 2 s) and whether Muse was pre-opened. Keep
   the `Museを待っています`/countdown status visible while waiting.

## 5. Privacy, temporary files, and clipboard (#19)

Run each check and write down the observed file/clipboard state.

1. **Waiting audio stays in memory**: while waiting, run
   `Get-ChildItem "$env:TEMP\muse-potter" -ErrorAction SilentlyContinue`.
   There must be no new WAV for idle speech.
2. **Confirmed utterance makes one temp WAV**: after a completed request, a
   file named `musepotter-<pid>-<id>.wav` appears briefly under
   `%TEMP%\muse-potter`. It is retained for about 30 seconds after a
   confirmed send and then removed. Confirm no extra WAVs remain after a
   minute.
3. **Cancel before paste**: start a request and press `取り消す` while
   recording or during the countdown. Confirm the status says
   `取り消しました。送信していません。`, no attachment/Enter was sent, and the
   temp WAV is removed immediately.
4. **Cancel after paste**: attach the WAV, then cancel if the UI allows it.
   If the app cannot safely remove the attachment it must say
   `Muse の小窓に音声が残っている場合があります。必要なら取り除いてください。`
   and keep the temp WAV for later cleanup. Check Muse to see whether one
   WAV remains; report the exact result.
5. **Registration privacy**: after recording a personal wake word, inspect
   `%APPDATA%\musePotter`. It must contain only `settings.json` and
   `custom-wakeword.rpw` (detection features). No registration WAV files may
   exist on disk.
6. **Clipboard preservation**: copy a unique piece of text (for example
   `clipboard-test-123`). Run a successful request. Open Notepad and paste
   with `Ctrl+V`; the original text must be back. Then repeat and copy new
   text from another app while the app is attaching; the new clipboard must
   not be overwritten and the app must stop without sending.
7. **Orphan cleanup**: while the app is closed, create an old
   `musepotter-999999-1.wav` file under `%TEMP%\muse-potter`; start the app
   and confirm stale files from dead processes are removed while unrelated
   files are left alone.

## 6. End-to-end send checks (#20)

For each of the four cases below, record whether the WAV is attached with no
text, whether Enter is sent once, and what appears in Muse Quick Access:

| Wake word | Muse state | Result |
| --- | --- | --- |
| Default `Hey Muse` slot | Already running / on screen | |
| Default `Hey Muse` slot | Not running | |
| Personal wake word | Already running | |
| Personal wake word | Not running | |

Steps for each case:

1. Put Muse in a known state. For "running", open Muse and leave it idle
   (including tray-resident). For "not running", quit Muse completely.
2. Make sure automatic sending is enabled (Settings switch or
   `--dev-auto-send`). Start Muse Potter and say the wake phrase, wait for the
   recording indicator, then speak one short request and stop.
3. Confirm the status shows waiting for Muse if it is launching, then
   attaching/sending, and finally `送りました。Muse の小窓で返事を見られます。`.
   Confirm no typed body text was added: only the WAV attachment is in the
   composer.
4. Confirm Muse receives one WAV and replies in the Quick Access window for
   both "Muse running" and "Muse not running" cases. Never claim this pass if
   only the app's own status changed.
5. Press Enter only once is handled by the app; verify Muse shows one message,
   not two. Confirm the temp WAV is gone after the retention period.

### Failure and fail-closed checks

Repeat one or more of these and record the message and whether any Enter was
sent:

- **Existing draft/attachment**: type text or attach another file in Muse
  Quick Access, then wake the app. It must show
  `Muse の小窓に書きかけの内容や添付があります。そのままにしました。`
  and must not overwrite the composer or send.
- **Focus move**: during the countdown switch to Notepad or another window.
  It must show `Muse の小窓が手前にありませんでした。送信していません。`
  (or target-changed guidance) and input must not go to Notepad.
- **Unreadable UI**: if Muse's Quick Access layout/version cannot be read by
  UI Automation, the app must show the unverified-state guidance and leave
  the send to the user.
- **Launch failure/timeout**: temporarily disable or break Muse's launch path
  if safe (for example test with Muse not installed in a throwaway account),
  or observe an explicit launch failure. It must show a plain explanation and
  must not retry or send.
- **Microphone permission/absence**: deny microphone access in Windows
  Privacy settings or disable the microphone. Confirm plain guidance and no
  send; re-enable and confirm recovery without restarting.
- **Uncertain send**: only test if a safe failure can be induced; the app
  must never retry Enter or double-send.

## 7. Uninstall, privacy, and license notes (#20)

- **Stop and uninstall app**: choose `終了` from the tray, delete the
  `muse-potter.exe` folder, remove `%APPDATA%\musePotter`, remove
  `%TEMP%\muse-potter`, and delete
  `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup\musePotter.cmd`
  if it exists. The app installs no service or driver and does not change
  Muse's own files or settings.
- **What is stored**: `settings.json` (simple preferences), optionally
  `custom-wakeword.rpw` (detection features only), and the temporary
  utterance WAVs above. No logs contain audio content, and no text
  transcription/STT engine is bundled.
- **License**: Muse Potter is Apache-2.0 (see `LICENSE`). Direct Rust
  dependencies are `cpal` (Apache-2.0), `eframe` (MIT OR Apache-2.0),
  `half` (MIT OR Apache-2.0), `hound` (Apache-2.0), `rustpotter`
  (Apache-2.0), `serde`/`serde_json` (MIT OR Apache-2.0),
  `thiserror` (MIT OR Apache-2.0), and Windows-only `windows`/`windows-sys`
  (MIT OR Apache-2.0). Transitive dependency versions and license fields are
  in `Cargo.lock`/crate metadata. Muse itself is Microsoft's app and is not
  bundled or modified here.
- **Record your results** with the completed tables above and the Muse
  version, Windows version, and any manual steps needed. This is the evidence
  for closing #19/#20.
