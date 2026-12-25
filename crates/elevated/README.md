# Winshot administrator helper

**Settings → General → Run as administrator** enables shortcuts, recording effects and scroll capture over administrator windows. The tray app keeps the user's usual access. An account with a linked administrator token can approve setup. The control is hidden in isolated tests, for standard accounts and when the main app is already elevated.

## Lifecycle

1. A direct request in Settings looks up the installed release's signed update manifest. The updater caches verified manifests under `Updates\manifest-cache`. A cache miss requests that exact version from GitHub. Both executables must match the signed file list before Winshot can request consent. An offline first installation needs that cache.
2. Windows asks for consent when the task is missing or needs repair. Setup verifies the account, app, helper and release again. It copies the helper into `%ProgramFiles%\Winshot Helper` and registers a visible task under `\Winshot Helper` for this user's SID. The task has one fixed action, no triggers and no stored password. Its arguments pin the app path and SID.
3. The desktop app creates a local pipe for its SID and session, then requests a task run for that session. The helper opens the pipe with anonymous impersonation level. It checks the app's Windows identity, executable path and signed release. The app checks the helper's process, protected path, session and file hash.
4. On a signed update, the protected helper verifies the newer bundled copy, stages it from the checked file handle and exits after replacement. Winshot reconnects. Failed installation restores the previous copy. A signed manifest beside the protected helper lets another account with an older app verify and use the newer helper offline. The helper refuses an unattended downgrade.
5. On disconnect the tray falls back to local hotkeys. Brief failures retry in the background. Disabling the option or quitting Winshot cancels the connection and releases the hooks. The task remains available for a later opt-in. The uninstaller asks to remove only the current account's task. The last account's removal also retires the protected copy. Windows may finish deleting a running image at reboot.

The task, protected copy, pipe and preference are separate from the ones of versions up to 1.0.14, whose helper speaks another protocol. That one stays until Winshot is uninstalled, so it still works after going back. Portable settings omit both administrator preferences. Importing settings cannot install the helper or grant consent.

## Requests and privacy

The wire format uses a little-endian 32-bit length and a bounded payload. The signed manifest has an 8 MiB limit. Other frames have a 16 KiB limit. The desktop app and helper reject unknown commands and verify session-specific identifiers before using events.

- The app supplies up to 64 configured shortcuts. Bare keys are limited to Print Screen and F1–F24. Other keys need Ctrl, Alt or Win. Settings suspends these bindings while assigning shortcuts. Matching actions return an ID.
- The recorder requests clicks and shortcut labels separately. Clicks must be inside the recording rectangle. Labels require a foreground administrator window that intersects the capture. They include shortcuts such as Ctrl+C and non-text commands such as Tab, Shift+Left and F5. Ordinary typing, Shift-only typing and AltGr are excluded. The helper sends completed labels and button effects without raw keyboard events. The recorder merges duplicates during focus changes.
- A scroll capture has an explicit rectangle and lifetime. A manual wheel turn in that rectangle wakes the capture worker and supplies an initial direction. The helper can center the pointer there and scroll the selected administrator window. Each automatic wheel action checks the window, process, pointer and modifiers. Escape cancels the capture. A failed burst returns to manual mode.
- Foreground requests are restricted to visible top-level windows of the authenticated Winshot process.

The helper has no request for launching a program, reading arbitrary files, entering text or interacting with a secure desktop.

## Development checks

```powershell
cargo test --locked -p winshot-elevated
cargo test --locked -p winshot-elevated --lib task::tests::in_memory -- --ignored
cargo test --locked -p winshot -- administrator
```

The second check requires the Windows Task Scheduler service. It builds and inspects a task definition in memory. None of these checks install a task, request elevation, send desktop input or use release signing credentials. The release fixtures use a test-only key. A locally packaged unsigned build must fail verification before requesting UAC.

## Interactive verification

Use a signed test release in an isolated Windows desktop with an administrator account running Winshot unelevated.

1. Decline the first consent prompt. Check that Settings remains off and local shortcuts work. Approve a second request. Check **Connected** and confirm the main process still runs unelevated.
2. Restart Winshot offline. The cached manifest should work without another consent prompt. Change a shortcut in Settings, verify suspension during assignment, then use Print Screen and a configured chord over an administrator window.
3. Record a test window with click effects and shortcut labels enabled. Confirm a click, Ctrl+C, Tab and Shift+Left appear once. Ordinary typing should stay out. In Studio, **Shortcuts only** should keep Ctrl+C and hide Tab and Shift+Left. Turn off the effects and check both preview and Studio.
4. Capture a long administrator window in both directions. Try Escape, moving the pointer outside the selection, holding Ctrl and switching the target window. Verify focus returns to Winshot when appropriate.
5. Close the helper and verify local recovery. Disable the option and restart Winshot. The task should remain dormant. Re-enable the option, update to a newer signed build and verify reconnection.
6. Check uninstall with a second account using the same computer. Removing the first account's task must preserve the other account's copy. Verify the final cleanup after removing the second task.
