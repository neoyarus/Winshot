using System.Windows.Controls;
using Microsoft.Win32;

namespace Winshot;

public sealed partial class SettingsWindowController
{
    private static readonly string[] TraySymbols =
    [
        "camera.viewfinder", "camera", "camera.fill", "camera.aperture", "viewfinder", "crop",
        "crop.rotate", "scissors", "rectangle.dashed", "square.dashed", "photo", "record.circle",
    ];

    private FrameworkElement MakeGeneralTabView()
    {
        var (scroll, stack) = Pane();
        Heading(stack, L("Language"));
        var languages = LanguageManager.AvailableLanguages;
        var code = LanguageManager.Shared.CurrentLanguage;
        Put(stack, Row(L("Language:"), Popup(languages.Select(language => language.Name).ToArray(),
            Array.FindIndex(languages, language => language.Code == code),
            i => LanguageManager.Shared.CurrentLanguage = languages[i].Code)), 4);
        Put(stack, Indented(Note(L("Restart the app to fully apply the new language."))), 20);

        Heading(stack, L("Application"));
        Put(stack, Indented(Toggle(L("Launch at login"), "launchAtLogin", AppController.LaunchAtLoginByDefault, SetLaunchAtLogin)), 6);
        if (ElevatedHelper.IsSupported) Put(stack, Indented(RunAsAdministratorToggle()), 6);
        Put(stack, Indented(Toggle(L("Hide menu bar icon"), "hideMenuBarIcon",
            changed: hidden => AppController.Shared.SetMenuBarIconVisible(!hidden))), 4);
        Put(stack, Indented(Note(L("Hotkeys still work. To show the icon again, re-launch macshot."))), 10);
        AddTrayIconChoices(stack);

        var urls = Toggle(L("Enable macshot:// URL scheme").Replace("Winshot://", "winshot://", StringComparison.Ordinal),
            "urlSchemeEnabled", true);
        var info = InfoIcon(L("URL scheme info"), L("Show supported URL scheme commands"), ShowUrlSchemeInfo);
        Put(stack, Indented(Across(4, urls, info)), 6);
        AddToggle(stack, L("Check for updates automatically"), "SUEnableAutomaticChecks", true, 4);
        AddToggle(stack, L("Check for beta updates"), "betaUpdatesEnabled", spacing: 20);

        AddAppearanceSettings(stack);
        AddSettingsBackup(stack);
        return scroll;
    }

    private void AddTrayIconChoices(Panel stack)
    {
        var modeKey = AppController.StatusBarIconModeKey;
        var symbolKey = AppController.StatusBarIconSymbolNameKey;
        bool custom = Defaults.String(modeKey) == "symbol";
        var presets = Popup([L("Presets"), .. TraySymbols], Array.IndexOf(TraySymbols, Defaults.String(symbolKey)) + 1, i =>
        {
            if (i == 0) return;
            Defaults.Set(symbolKey, TraySymbols[i - 1]);
            AppController.Shared.RefreshStatusBarIcon();
        });
        presets.IsEnabled = custom;
        var mode = Popup([L("Default"), L("Custom symbol")], custom ? 1 : 0, i =>
        {
            Defaults.Set(modeKey, i == 1 ? "symbol" : "default");
            presets.IsEnabled = i == 1;
            AppController.Shared.RefreshStatusBarIcon();
        });
        Put(stack, Row(L("Menu bar icon:"), mode), 6);
        Put(stack, Indented(presets), 6);
    }

    /// <summary>
    /// Windows-only (unlike macshot): lets shortcuts, recording overlays and scroll capture work while an app running
    /// as administrator is in front, through the helper <see cref="ElevatedHelper"/> installs with one UAC prompt.
    /// Shown only on administrator accounts. Declining the prompt leaves it unchecked.
    /// </summary>
    private CheckBox RunAsAdministratorToggle()
    {
        CheckBox? box = null;
        bool reverting = false;
        box = Checkbox(L("Run as administrator"), ElevatedHelper.IsEnabled, async enabled =>
        {
            if (reverting) return;
            if (!enabled)
            {
                ElevatedHelper.Disable();
                return;
            }
            box!.IsEnabled = false;
            bool on = await ElevatedHelper.EnableAsync();
            box.IsEnabled = true;
            if (on) return;
            reverting = true;
            box.IsChecked = false;
            reverting = false;
        });
        return box;
    }

    private static void SetLaunchAtLogin(bool enabled)
    {
        try
        {
            const string key = @"Software\Microsoft\Windows\CurrentVersion\Run";
            using var run = Registry.CurrentUser.CreateSubKey(key);
            if (enabled) run.SetValue(PlatformText.AppName, $"\"{AppPaths.ExecutablePath}\"", RegistryValueKind.String);
            else run.DeleteValue(PlatformText.AppName, throwOnMissingValue: false);
        }
        catch (Exception ex) when (ex is UnauthorizedAccessException or IOException or System.Security.SecurityException)
        {
            Log.Error("Failed to update login item", ex);
        }
    }

    private sealed record ThemePreset(Func<string> Title, Color Accent, Color Icon, Color Background);

    private static readonly ThemePreset[] ThemePresets =
    [
        new(() => L("Default"), ToolbarLayout.DefaultAccentColor, ToolbarLayout.DefaultIconColor, ToolbarLayout.DefaultBgColor),
        new(() => L("Classic"), ColorExtensions.RGBA(0, .48, 1, 1), Colors.White, ColorExtensions.White(.12, 1)),
        new(() => L("Ocean"), ColorExtensions.RGBA(.20, .70, .75, 1), Colors.White, ColorExtensions.RGBA(.08, .12, .18, 1)),
        new(() => L("Sunset"), ColorExtensions.RGBA(1, .55, .20, 1), Colors.White, ColorExtensions.RGBA(.15, .10, .12, 1)),
        new(() => L("Forest"), ColorExtensions.RGBA(.30, .75, .45, 1), Colors.White, ColorExtensions.RGBA(.08, .14, .10, 1)),
        new(() => L("Mono"), ColorExtensions.White(.30, 1), Colors.White, ColorExtensions.White(.10, 1)),
    ];

    private void AddAppearanceSettings(Panel stack)
    {
        Heading(stack, L("Appearance"));

        var presets = Popup([.. ThemePresets.Select(p => p.Title()), L("Custom")], 0);
        bool updatingPresetSelection = false;

        void UpdatePresetSelection()
        {
            int index = Array.FindIndex(ThemePresets, preset =>
                CloseColors(ToolbarLayout.AccentColor, preset.Accent) &&
                CloseColors(ToolbarLayout.StoredIconColor, preset.Icon) &&
                CloseColors(ToolbarLayout.StoredBgColor, preset.Background));
            updatingPresetSelection = true;
            presets.SelectedIndex = index < 0 ? ThemePresets.Length : index;
            updatingPresetSelection = false;
        }

        Button Well(string label, Func<Color> read, Action<Color> save) => ColorWell(label, read, color =>
        {
            save(color);
            NotifyToolbarColorChange();
            UpdatePresetSelection();
        }, opaque: false);

        var accent = Well(L("Accent"), () => ToolbarLayout.AccentColor, ToolbarLayout.SaveAccentColor);
        var icon = Well(L("Icon"), () => ToolbarLayout.StoredIconColor, ToolbarLayout.SaveIconColor);
        var background = Well(L("Background"), () => ToolbarLayout.StoredBgColor, ToolbarLayout.SaveBgColor);
        void UpdateColorWellsEnabled() => icon.IsEnabled = background.IsEnabled = HUDAppearanceExtensions.Current != HUDAppearance.Light;

        var appearances = HUDAppearanceExtensions.AllCases;
        Put(stack, Row(L("Toolbar appearance:"), Popup(appearances.Select(a => a.SettingsTitle()).ToArray(),
            Array.IndexOf(appearances, HUDAppearanceExtensions.Current), i =>
            {
                Defaults.Set(HUDAppearanceExtensions.DefaultsKey, appearances[i].RawValue());
                UpdateColorWellsEnabled();
                NotifyToolbarColorChange();
            })), 12);
        UpdateColorWellsEnabled();
        UpdatePresetSelection();

        presets.SelectionChanged += (_, _) =>
        {
            if (updatingPresetSelection || presets.SelectedIndex is < 0 || presets.SelectedIndex >= ThemePresets.Length) return;
            ApplyTheme(ThemePresets[presets.SelectedIndex]);
        };

        void ApplyTheme(ThemePreset preset)
        {
            ToolbarLayout.SaveAccentColor(preset.Accent);
            ToolbarLayout.SaveIconColor(preset.Icon);
            ToolbarLayout.SaveBgColor(preset.Background);
            SetWellColor(accent, preset.Accent);
            SetWellColor(icon, preset.Icon);
            SetWellColor(background, preset.Background);
            NotifyToolbarColorChange();
            UpdatePresetSelection();
        }

        StackPanel Column(Button well, string caption)
        {
            var col = new StackPanel();
            var label = Text(caption, 11, Secondary);
            label.HorizontalAlignment = HorizontalAlignment.Center;
            well.HorizontalAlignment = HorizontalAlignment.Center;
            Put(col, well, 4);
            Put(col, label);
            return col;
        }
        Put(stack, Row(L("Theme:"), presets), 12);
        Put(stack, Indented(Across(20, Column(accent, L("Accent")), Column(icon, L("Icon")),
            Column(background, L("Background")))), 20);
    }

    private static bool CloseColors(Color a, Color b) =>
        Math.Abs(a.R - b.R) <= 2 && Math.Abs(a.G - b.G) <= 2 &&
        Math.Abs(a.B - b.B) <= 2 && Math.Abs(a.A - b.A) <= 2;

    private static void NotifyToolbarColorChange() => AppNotifications.Post(ToolbarNotifications.ToolbarColorsDidChange);

    private void AddSettingsBackup(Panel stack)
    {
        Heading(stack, L("Settings Backup"));
        Put(stack, Indented(Across(8, Button(L("Export Settings…"), async _ => await ExportSettings()),
            Button(L("Import Settings…"), async _ => await ImportSettings()))), 6);
        Put(stack, Indented(Note(L("Export your preferences to a file to move them to another Mac or a clean install. Upload credentials, your save folder, and screenshot history are not included. Settings are stored inside macshot's app container."))), 6);
        var reveal = Button(L("Reveal Settings File in Finder"), _ =>
        {
            if (File.Exists(Defaults.FilePath)) Shell.RevealInExplorer(Defaults.FilePath);
            else Shell.Open(AppPaths.Ensure(Path.GetDirectoryName(Defaults.FilePath)!));
        }, bordered: false);
        reveal.FontSize = 11;
        Put(stack, Indented(reveal));
    }

    private async Task ExportSettings()
    {
        var window = Window;
        if (window == null) return;
        try
        {
            var result = await Task.Run(SettingsPortability.ExportData);
            if (Window != window) return;
            var panel = new SaveFileDialog
            {
                Title = L("Export Settings"), FileName = SettingsPortability.SuggestedExportFilename(),
                DefaultExt = ".json", Filter = "JSON (*.json)|*.json", AddExtension = true,
            };
            if (panel.ShowDialog(window) != true) return;
            await Task.Run(() => AtomicFile.WriteAllBytes(panel.FileName, result.Data));
            if (Window != window || result.SkippedLargeKeys.Count == 0) return;
            string message = result.SkippedLargeKeys.SequenceEqual(["beautifyCustomBgImageData"])
                ? L("Your custom Beautify background image was too large to include. Everything else was saved.")
                : L("A few large items were too big to include. Everything else was saved.");
            Alert.Show(L("Settings exported"), message, Alert.Style.Informational, window);
        }
        catch (Exception ex)
        {
            if (Window == window) Alert.Show(L("Export failed"), ex.Message, owner: window);
            else Log.Error("Settings export failed", ex);
        }
    }

    private async Task ImportSettings()
    {
        var window = Window;
        if (window == null) return;
        try
        {
            var panel = new OpenFileDialog { Title = L("Import Settings") };
            if (panel.ShowDialog(window) != true) return;
            var data = await File.ReadAllBytesAsync(panel.FileName);
            if (Window != window) return;
            var confirm = new Alert
            {
                MessageText = L("Replace your current settings?"),
                InformativeText = L("Importing will replace your current preferences with the ones in this file. Your save folder, upload credentials, and screenshot history are kept. This cannot be undone."),
                Buttons = { L("Import"), L("Cancel") },
            };
            if (confirm.RunModal(window) != 0) return;
            var languageBeforeImport = LanguageManager.Shared.CurrentLanguage;
            var result = SettingsPortability.ImportData(data);
            AppController.Shared.ReapplySettingsAfterImport();
            MigrateSettings();
            var importedLanguage = LanguageManager.Shared.CurrentLanguage;
            if (importedLanguage != languageBeforeImport) LanguageManager.Shared.CurrentLanguage = importedLanguage;
            NotifyToolbarColorChange();
            _scrollOffsets.Clear();
            window.Content = BuildWindowContent();
            ShowTab(CurrentTabId);
            var imported = new Alert
            {
                MessageText = L("Settings imported"),
                InformativeText = LF("%d settings were applied. Relaunch macshot to apply all changes.", result.AppliedCount),
                Buttons = { L("Relaunch Now"), L("Later") },
                AlertStyle = Alert.Style.Informational,
            };
            if (imported.RunModal(window) == 0) RelaunchHandoff.RelaunchApp();
        }
        catch (Exception ex)
        {
            if (Window == window) Alert.Show(L("Import failed"), ex.Message, owner: window);
            else Log.Error("Settings import failed", ex);
        }
    }

    private static void MigrateSettings()
    {
        if (!Defaults.Has("ocrAction")) SetInteger("ocrAction", Defaults.Bool("autoCopyOCRText", true) ? 0 : 1);
        if (Defaults.Object("quickModeCopyToClipboard") is not bool copy) return;
        var mode = copy ? QuickCaptureMode.CopyImage : Defaults.Bool("autoCopyToClipboard", true)
            ? QuickCaptureMode.SaveAndCopyImage : QuickCaptureMode.SaveToFile;
        SetInteger(SavePreferenceExtensions.QuickCaptureModeKey, (int)mode);
        Defaults.Remove("quickModeCopyToClipboard");
        Defaults.Remove("autoCopyToClipboard");
    }
}
