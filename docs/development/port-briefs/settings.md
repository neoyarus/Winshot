# Area: settings — Settings window, hotkeys, keyboard shortcut matching

Branch: `port/settings`. Stubs file: `src/Winshot/_Stubs/settings.Stubs.cs`.

## Swift sources → C# targets (paths relative to `reference/macshot/macshot/`)
- `UI/Windows/SettingsWindowController.swift` (3.9k lines) → `src/Winshot/UI/Windows/SettingsWindowController.cs` (+ partial files per pane)
- `Services/HotkeyManager.swift`, `KeyboardShortcutMatcher.swift`, `ToolShortcutManager.swift`, `EditorCommandShortcutManager.swift` → `src/Winshot/Services/`
- Tests → `tests/Winshot.Tests/Settings/`: port `macshotTests/ShortcutTests.swift`, `LocalizationTests.swift` (adapted: every `L("…")` key used in the C# code base that exists in `en.strings` must exist in all 40 `.strings` files — make it a test over `Resources/Localization`), and other settings-related tests.

## Decisions already made
- Settings window = the same panes/tabs, sections, controls, order, labels, help texts and defaults as macshot (General, Tools, Recording, Shortcuts, Upload, Appearance, Advanced/About… — whatever the Swift builds). Standard titled Windows window (not resizable if macshot's isn't), dark/light following the app theme, contents laid out like the macOS window. Use the macOS-styled controls from the toolbar area (`MacControls` factory + `MacControlStyles.xaml`, stub per the [toolbar brief](toolbar.md) if not present) for checkboxes, popups, sliders, segmented controls, color wells and shortcut recorder fields so the look matches macshot.
- Every setting reads/writes the same `Defaults` keys with the same defaults; live-apply side effects call into the app/other areas exactly as Swift does (`AppController.Shared.RefreshStatusBarIcon()`, `SetMenuBarIconVisible`, re-registering hotkeys, `ToolbarNotifications.ToolbarColorsDidChange`, language change via `LanguageManager.Shared.CurrentLanguage`, etc. — stub what isn't in the foundation).
- Drop macOS-only controls silently (no replacement text): Liquid Glass, permission sections, the SF Symbol name text field + its help text for the menu bar icon (keep the preset icon choices; map them to `SymbolIcons` names), the Apple translation provider choice, "Move to Applications". Keep "Check for beta updates" (the app area implements a GitHub Releases updater). Launch at login → `HKCU\...\Run` value `Winshot` = `"<exe path>"`.
- Hotkeys (`HotkeyManager`): port slots, defaults (Cmd→Ctrl: Ctrl+Shift+X capture area, Ctrl+Shift+F full screen, Ctrl+Shift+R record area, Ctrl+Shift+H history, Ctrl+Shift+T OCR, Ctrl+Shift+S quick capture; others unbound), conflict resolution (`assignHotkey` clears duplicates), display strings (`PlatformText.ShortcutDisplay`, layout-aware key names via `ToUnicodeEx`/`GetKeyNameText`), menu shortcut text for `NativeMenuItem.Shortcut`, registration on top of `GlobalHotkeys`. Store Windows virtual-key codes + Windows modifier flags under the same keys (`hotkeyKeyCode`, `hotkeyModifiers` and per-slot keys) — document the encoding. The shortcut recorder field captures the next chord (modifiers required unless F-key), Esc cancels, Backspace clears, exactly like macshot's recorder.
- `KeyboardShortcutMatcher`: layout-aware character matching (QWERTZ/AZERTY/Dvorak, non-Latin layouts falling back to an ASCII-capable layout) using `ToUnicodeEx` with the active HKL; `ToolShortcutManager` single-key tool shortcuts; `EditorCommandShortcutManager` configurable undo/redo chords — same APIs as Swift.
- Expose `SettingsWindowController.Show()` (and the pane-selection entry points Swift exposes) for the app area.

## Deliverable checks
- Build 0 errors; tests pass (including the localization completeness test).
- `[SelfTestCheck("settings.render")]`: render every settings pane to PNG (Dark and Light) and compare with the Swift layout code; iterate until spacing/alignment match.
