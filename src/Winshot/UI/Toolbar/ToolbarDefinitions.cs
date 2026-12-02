namespace Winshot;

// Port of macshot UI/Toolbar/ToolbarDefinitions.swift.

public static class ToolbarNotifications
{
    public const string ToolbarColorsDidChange = "toolbarColorsDidChange";
}

/// <summary>Toolbar buttons drawn directly in the OverlayView (not a separate window).</summary>
public abstract record ToolbarButtonAction
{
    private ToolbarButtonAction() { }

    public sealed record Tool(AnnotationTool Value) : ToolbarButtonAction;
    public sealed record Simple(ToolbarSimpleAction Value) : ToolbarButtonAction;

    public static ToolbarButtonAction For(AnnotationTool tool) => new Tool(tool);
    public static ToolbarButtonAction For(ToolbarSimpleAction a) => new Simple(a);

    public static readonly ToolbarButtonAction Color = new Simple(ToolbarSimpleAction.Color);
    public static readonly ToolbarButtonAction SizeDisplay = new Simple(ToolbarSimpleAction.SizeDisplay);
    public static readonly ToolbarButtonAction Undo = new Simple(ToolbarSimpleAction.Undo);
    public static readonly ToolbarButtonAction Redo = new Simple(ToolbarSimpleAction.Redo);
    public static readonly ToolbarButtonAction Copy = new Simple(ToolbarSimpleAction.Copy);
    public static readonly ToolbarButtonAction Save = new Simple(ToolbarSimpleAction.Save);
    public static readonly ToolbarButtonAction Pin = new Simple(ToolbarSimpleAction.Pin);
    public static readonly ToolbarButtonAction Ocr = new Simple(ToolbarSimpleAction.Ocr);
    public static readonly ToolbarButtonAction AutoRedact = new Simple(ToolbarSimpleAction.AutoRedact);
    public static readonly ToolbarButtonAction Beautify = new Simple(ToolbarSimpleAction.Beautify);
    public static readonly ToolbarButtonAction BeautifyStyle = new Simple(ToolbarSimpleAction.BeautifyStyle);
    public static readonly ToolbarButtonAction Cancel = new Simple(ToolbarSimpleAction.Cancel);
    public static readonly ToolbarButtonAction MoveSelection = new Simple(ToolbarSimpleAction.MoveSelection);
    public static readonly ToolbarButtonAction AdjustSelection = new Simple(ToolbarSimpleAction.AdjustSelection);
    public static readonly ToolbarButtonAction DelayCapture = new Simple(ToolbarSimpleAction.DelayCapture);
    public static readonly ToolbarButtonAction Upload = new Simple(ToolbarSimpleAction.Upload);
    public static readonly ToolbarButtonAction Share = new Simple(ToolbarSimpleAction.Share);
    public static readonly ToolbarButtonAction RemoveBackground = new Simple(ToolbarSimpleAction.RemoveBackground);
    public static readonly ToolbarButtonAction InvertColors = new Simple(ToolbarSimpleAction.InvertColors);
    public static readonly ToolbarButtonAction Loupe = new Simple(ToolbarSimpleAction.Loupe);
    public static readonly ToolbarButtonAction Translate = new Simple(ToolbarSimpleAction.Translate);
    public static readonly ToolbarButtonAction Record = new Simple(ToolbarSimpleAction.Record);
    public static readonly ToolbarButtonAction StartRecord = new Simple(ToolbarSimpleAction.StartRecord);
    public static readonly ToolbarButtonAction StopRecord = new Simple(ToolbarSimpleAction.StopRecord);
    public static readonly ToolbarButtonAction MouseHighlight = new Simple(ToolbarSimpleAction.MouseHighlight);
    public static readonly ToolbarButtonAction SystemAudio = new Simple(ToolbarSimpleAction.SystemAudio);
    public static readonly ToolbarButtonAction MicAudio = new Simple(ToolbarSimpleAction.MicAudio);
    public static readonly ToolbarButtonAction Detach = new Simple(ToolbarSimpleAction.Detach);
    public static readonly ToolbarButtonAction ScrollCapture = new Simple(ToolbarSimpleAction.ScrollCapture);
    public static readonly ToolbarButtonAction AddCapture = new Simple(ToolbarSimpleAction.AddCapture);
    public static readonly ToolbarButtonAction ShowKeystrokes = new Simple(ToolbarSimpleAction.ShowKeystrokes);
    public static readonly ToolbarButtonAction Webcam = new Simple(ToolbarSimpleAction.Webcam);
    public static readonly ToolbarButtonAction RecordSettings = new Simple(ToolbarSimpleAction.RecordSettings);
    public static readonly ToolbarButtonAction Effects = new Simple(ToolbarSimpleAction.Effects);

    /// <summary>The tool for a <c>.tool(x)</c> action, else null.</summary>
    public AnnotationTool? ToolValue => this is Tool t ? t.Value : null;
    /// <summary>The simple action for non-tool actions, else null.</summary>
    public ToolbarSimpleAction? SimpleValue => this is Simple s ? s.Value : null;
}

/// <summary>All non-tool cases of macshot's ToolbarButtonAction enum.</summary>
public enum ToolbarSimpleAction
{
    Color, SizeDisplay, Undo, Redo, Copy, Save, Pin, Ocr, AutoRedact, Beautify, BeautifyStyle, Cancel,
    MoveSelection, AdjustSelection, DelayCapture, Upload, Share, RemoveBackground, InvertColors, Loupe,
    Translate,
    Record,       // enters recording mode (shows recording toolbar)
    StartRecord,  // actually starts recording
    StopRecord, MouseHighlight, SystemAudio, MicAudio, Detach, ScrollCapture,
    AddCapture,   // editor only: capture a new region and append to the canvas
    ShowKeystrokes, Webcam,
    RecordSettings, // recording mode: open format/FPS/when-done popover
    Effects,        // image effects (adjustments + presets)
}

public sealed class ToolbarButton
{
    public ToolbarButtonAction Action { get; }
    /// <summary>SF Symbol name (rendered through <see cref="SymbolIcons"/>), or "_custom.*" for custom-drawn glyphs.</summary>
    public string? SfSymbol { get; }
    public string Tooltip { get; }
    public bool IsSelected { get; set; }
    public Color TintColor { get; set; } = ToolbarLayout.IconColor;
    /// <summary>Optional status tint that remains visible while selected.</summary>
    public Color? SelectedTintColor { get; set; }
    /// <summary>For color swatches.</summary>
    public Color? BgColor { get; set; }
    /// <summary>Draw small corner triangle to indicate right-click options.</summary>
    public bool HasContextMenu { get; set; }

    public ToolbarButton(ToolbarButtonAction action, string? sfSymbol, string tooltip)
    {
        Action = action;
        SfSymbol = sfSymbol;
        Tooltip = tooltip;
    }
}

public enum ToolbarCustomAction
{
    Upload = 1001,
    Pin = 1002,
    Ocr = 1003,
    Beautify = 1004,
    RemoveBackground = 1005,
    AutoRedact = 1006,
    Reserved1007 = 1007,
    Translate = 1008,
    Record = 1009,
    ScrollCapture = 1010,
    InvertColors = 1011,
    Share = 1012,
    Effects = 1013,
}

public static class ToolbarCustomActions
{
    public static ToolbarCustomAction[] AllKnownActions =>
    [
        ToolbarCustomAction.Upload,
        ToolbarCustomAction.Pin, ToolbarCustomAction.Ocr, ToolbarCustomAction.Beautify, ToolbarCustomAction.RemoveBackground,
        ToolbarCustomAction.AutoRedact, ToolbarCustomAction.Reserved1007, ToolbarCustomAction.Translate, ToolbarCustomAction.Record,
        ToolbarCustomAction.ScrollCapture, ToolbarCustomAction.InvertColors, ToolbarCustomAction.Share, ToolbarCustomAction.Effects,
    ];

    public static ToolbarCustomAction[] BottomToolbarActions =>
        [ToolbarCustomAction.InvertColors, ToolbarCustomAction.Effects, ToolbarCustomAction.Beautify, ToolbarCustomAction.RemoveBackground];

    public static ToolbarCustomAction[] RightToolbarActions =>
    [
        ToolbarCustomAction.Share, ToolbarCustomAction.Upload, ToolbarCustomAction.Pin, ToolbarCustomAction.Ocr,
        ToolbarCustomAction.Translate, ToolbarCustomAction.ScrollCapture, ToolbarCustomAction.Record,
    ];

    public static ToolbarCustomAction[] BottomSettingsActions => BottomToolbarActions;

    public static ToolbarCustomAction[] RightSettingsActions =>
    [
        ToolbarCustomAction.Upload, ToolbarCustomAction.Pin, ToolbarCustomAction.Ocr, ToolbarCustomAction.AutoRedact,
        ToolbarCustomAction.Translate, ToolbarCustomAction.Record, ToolbarCustomAction.ScrollCapture, ToolbarCustomAction.Share,
    ];

    /// <summary>Yellow tint for active beautify/effects (NSColor(calibratedRed: 1, green: 0.8, blue: 0.2)).</summary>
    public static readonly Color ActiveYellow = ColorExtensions.RGBA(1.0, 0.8, 0.2, 1.0);

    extension(ToolbarCustomAction action)
    {
        public string SettingsLabel => action switch
        {
            ToolbarCustomAction.Upload => L("Upload"),
            ToolbarCustomAction.Pin => L("Pin (floating window)"),
            ToolbarCustomAction.Ocr => L("OCR & QR"),
            ToolbarCustomAction.Beautify => L("Beautify"),
            ToolbarCustomAction.RemoveBackground => L("Remove Background"),
            ToolbarCustomAction.AutoRedact => L("Auto-Redact sensitive data"),
            ToolbarCustomAction.Reserved1007 => "",
            ToolbarCustomAction.Translate => L("Translate"),
            ToolbarCustomAction.Record => L("Record screen"),
            ToolbarCustomAction.ScrollCapture => L("Scroll Capture"),
            ToolbarCustomAction.InvertColors => L("Invert Colors"),
            ToolbarCustomAction.Share => L("Share"),
            ToolbarCustomAction.Effects => L("Adjust (Image Effects)"),
            _ => "",
        };

        public ToolbarButton? MakeToolbarButton(
            bool beautifyEnabled = false,
            bool translateEnabled = false,
            bool effectsActive = false,
            bool isRecording = false,
            bool isEditorMode = false)
        {
            switch (action)
            {
                case ToolbarCustomAction.Upload:
                    return new ToolbarButton(ToolbarButtonAction.Upload, "icloud.and.arrow.up", L("Upload")) { HasContextMenu = true };
                case ToolbarCustomAction.Pin:
                    return new ToolbarButton(ToolbarButtonAction.Pin, "pin.fill", L("Pin"));
                case ToolbarCustomAction.Ocr:
                    return new ToolbarButton(ToolbarButtonAction.Ocr, "doc.text.viewfinder", L("OCR & QR"));
                case ToolbarCustomAction.Beautify:
                {
                    var button = new ToolbarButton(ToolbarButtonAction.Beautify, "sparkles", L("Beautify"));
                    if (beautifyEnabled)
                    {
                        button.TintColor = ActiveYellow;
                        button.SelectedTintColor = ActiveYellow;
                    }
                    return button;
                }
                case ToolbarCustomAction.RemoveBackground:
                    // macOS 14+ only in macshot; available on all supported Windows versions.
                    return new ToolbarButton(ToolbarButtonAction.RemoveBackground, "person.crop.circle.dashed", L("Remove Background"));
                case ToolbarCustomAction.AutoRedact:
                case ToolbarCustomAction.Reserved1007:
                    return null;
                case ToolbarCustomAction.Translate:
                    return new ToolbarButton(ToolbarButtonAction.Translate, "translate", L("Translate")) { IsSelected = translateEnabled, HasContextMenu = true };
                case ToolbarCustomAction.Record:
                    if (isEditorMode) return null;
                    return new ToolbarButton(ToolbarButtonAction.Record, "video.fill", L("Record")) { TintColor = ToolbarLayout.IconColor };
                case ToolbarCustomAction.ScrollCapture:
                    if (isRecording || isEditorMode) return null;
                    return new ToolbarButton(ToolbarButtonAction.ScrollCapture, "scroll", L("Scroll Capture"));
                case ToolbarCustomAction.InvertColors:
                    return new ToolbarButton(ToolbarButtonAction.InvertColors, "circle.righthalf.filled.inverse", L("Invert Colors"));
                case ToolbarCustomAction.Share:
                    return new ToolbarButton(ToolbarButtonAction.Share, "square.and.arrow.up", L("Share"));
                case ToolbarCustomAction.Effects:
                {
                    var button = new ToolbarButton(ToolbarButtonAction.Effects, "slider.horizontal.3", L("Adjust"));
                    if (effectsActive) button.TintColor = ActiveYellow;
                    return button;
                }
            }
            return null;
        }
    }
}

public static class ToolbarActionPreferences
{
    public const string EnabledDefaultsKey = "enabledActions";
    public const string KnownDefaultsKey = "knownActionTags";

    public static int[] AllKnownRawValues => ToolbarCustomActions.AllKnownActions.Select(a => (int)a).ToArray();
    public static int[] DefaultEnabledRawValues => AllKnownRawValues;

    public static List<int>? EnabledRawValuesAfterMigration()
    {
        var enabledActions = Defaults.IntArray(EnabledDefaultsKey);
        var knownActionTags = Defaults.IntArray(KnownDefaultsKey);
        var newTags = AllKnownRawValues.Where(t => !(knownActionTags ?? []).Contains(t)).ToList();

        if (newTags.Count > 0)
        {
            if (enabledActions == null)
                enabledActions = AllKnownRawValues.ToList();
            else if (knownActionTags == null)
            {
                // Upgrading from a version before knownActionTags tracking was added.
            }
            else
                enabledActions = enabledActions.Concat(newTags).ToList();
            Defaults.Set(EnabledDefaultsKey, enabledActions);
            Defaults.Set(KnownDefaultsKey, AllKnownRawValues);
        }
        return enabledActions;
    }

    public static bool IsEnabled(ToolbarCustomAction action, List<int>? enabledActions) =>
        enabledActions == null || enabledActions.Contains((int)action);
}

/// <summary>
/// Toolbar, popover and HUD color scheme (Settings › Appearance › Toolbar appearance).
/// A missing default stays dark so existing installs keep their look.
/// </summary>
public enum HUDAppearance
{
    Dark,
    Light,
    System,
}

public static class HUDAppearanceExtensions
{
    public const string DefaultsKey = "hudAppearance";

    public static HUDAppearance[] AllCases => [HUDAppearance.Dark, HUDAppearance.Light, HUDAppearance.System];

    public static string RawValue(this HUDAppearance a) => a switch
    {
        HUDAppearance.Light => "light",
        HUDAppearance.System => "system",
        _ => "dark",
    };

    public static HUDAppearance FromRaw(string? raw) => raw switch
    {
        "light" => HUDAppearance.Light,
        "system" => HUDAppearance.System,
        _ => HUDAppearance.Dark,
    };

    public static HUDAppearance Current => FromRaw(Defaults.String(DefaultsKey));

    public static string SettingsTitle(this HUDAppearance a) => a switch
    {
        HUDAppearance.Dark => L("Dark"),
        HUDAppearance.Light => L("Light"),
        _ => L("Follow System"),
    };

    /// <summary>Dark and light are fixed. System picks between them from the Windows app theme.</summary>
    public static HUDAppearance Resolved(this HUDAppearance a) => a switch
    {
        HUDAppearance.Dark => HUDAppearance.Dark,
        HUDAppearance.Light => HUDAppearance.Light,
        _ => SystemAppearance.IsDarkMode ? HUDAppearance.Dark : HUDAppearance.Light,
    };
}

/// <summary>
/// Posts <see cref="ToolbarNotifications.ToolbarColorsDidChange"/> when Windows switches between light and dark
/// while the toolbar follows it, so open chrome repaints (HUDSystemAppearanceObserver).
/// </summary>
public sealed class HUDSystemAppearanceObserver
{
    private bool _systemIsLight;

    public HUDSystemAppearanceObserver()
    {
        _systemIsLight = !SystemAppearance.IsDarkMode;
        MessageWindow.Shared.SettingsChanged += SystemAppearanceMayHaveChanged;
    }

    private void SystemAppearanceMayHaveChanged()
    {
        bool isLight = !SystemAppearance.IsDarkMode;
        if (isLight == _systemIsLight) return;
        _systemIsLight = isLight;
        if (HUDAppearanceExtensions.Current != HUDAppearance.System) return;
        AppNotifications.Post(ToolbarNotifications.ToolbarColorsDidChange);
    }
}

public static class ToolbarLayout
{
    // Default theme colors (Flameshot purple style)
    public static readonly Color DefaultAccentColor = ColorExtensions.RGBA(0.55, 0.30, 0.85, 1.0);
    public static readonly Color DefaultIconColor = Colors.White;
    public static readonly Color DefaultBgColor = ColorExtensions.White(0.12, 1.0);
    /// <summary>Fixed light HUD. Stored theme colors stay put, so a saved dark theme is still there in Dark mode.</summary>
    public static readonly Color LightBgColor = ColorExtensions.White(0.96, 1.0);
    public static readonly Color LightIconColor = ColorExtensions.White(0.15, 1.0);

    // User-customizable colors. Settings wells read the stored colors. Chrome reads IconColor / BgColor,
    // which apply the HUD appearance.
    public static Color AccentColor => Defaults.Color("toolbarAccentColor") ?? DefaultAccentColor;
    public static Color StoredIconColor => Defaults.Color("toolbarIconColor") ?? DefaultIconColor;
    public static Color StoredBgColor => Defaults.Color("toolbarBgColor") ?? DefaultBgColor;

    private static (Color Background, Color Icon) Palette(HUDAppearance resolved) => resolved switch
    {
        HUDAppearance.Light => (LightBgColor, LightIconColor),
        _ => (StoredBgColor, StoredIconColor),
    };

    /// <summary>True while the fixed light palette is in effect (Light, or Follow System in light mode).</summary>
    public static bool UsesLightPalette => HUDAppearanceExtensions.Current.Resolved() == HUDAppearance.Light;

    public static Color IconColor => Palette(HUDAppearanceExtensions.Current.Resolved()).Icon;
    public static Color BgColor => Palette(HUDAppearanceExtensions.Current.Resolved()).Background;
    public static Color HandleColor => AccentColor;
    public const double CornerRadius = 6;

    public static void SaveAccentColor(Color color) => Defaults.Set("toolbarAccentColor", color);
    public static void SaveIconColor(Color color) => Defaults.Set("toolbarIconColor", color);
    public static void SaveBgColor(Color color) => Defaults.Set("toolbarBgColor", color);

    /// <summary>
    /// True when chrome on <paramref name="color"/> should use the light (aqua) control appearance
    /// (NSAppearance .aqua vs .darkAqua from HSB brightness &gt; 0.5).
    /// </summary>
    public static bool IsLightBackground(Color color) => color.HSB.Brightness > 0.5;

    /// <summary>Appearance matching the effective toolbar background brightness (true = light/aqua).</summary>
    public static bool AppearanceIsLight => IsLightBackground(BgColor);

    /// <summary>Text color for system-style labels inside chrome (labelColor under ToolbarLayout.appearance).</summary>
    public static Color LabelColor => AppearanceIsLight ? Color.FromArgb(0xD9, 0, 0, 0) : Color.FromArgb(0xD9, 0xFF, 0xFF, 0xFF);
    /// <summary>secondaryLabelColor under ToolbarLayout.appearance.</summary>
    public static Color SecondaryLabelColor => AppearanceIsLight ? Color.FromArgb(0x80, 0, 0, 0) : Color.FromArgb(0x8C, 0xFF, 0xFF, 0xFF);

    /// <summary>Reset all colors to defaults.</summary>
    public static void ResetColors()
    {
        Defaults.Remove("toolbarAccentColor");
        Defaults.Remove("toolbarIconColor");
        Defaults.Remove("toolbarBgColor");
    }

    // Bottom toolbar items (drawing tools + colors + undo/redo + processing actions)
    public static List<ToolbarButton> BottomButtons(
        AnnotationTool? selectedTool, Color selectedColor, bool beautifyEnabled = false,
        int beautifyStyleIndex = 0, bool hasAnnotations = false, bool isRecording = false,
        bool effectsActive = false)
    {
        // Hide the bottom bar entirely while recording
        if (isRecording) return new List<ToolbarButton>();

        var buttons = new List<ToolbarButton>();

        // Get enabled tools — migrate: only add tools that are brand-new.
        // Track introduced tools in `knownToolRawValues` so user-disabled tools are never re-enabled.
        var allKnownToolRawValues = AnnotationToolCases.AllCases.Where(t => t != AnnotationTool.TranslateOverlay).Select(t => (int)t).ToList();
        var enabledRawValues = Defaults.IntArray("enabledTools");
        var knownToolRawValues = Defaults.IntArray("knownToolRawValues");
        var newToolRaws = allKnownToolRawValues.Where(r => !(knownToolRawValues ?? []).Contains(r)).ToList();
        if (newToolRaws.Count > 0)
        {
            if (enabledRawValues == null)
                enabledRawValues = allKnownToolRawValues; // Fresh install: enable everything.
            else if (knownToolRawValues == null)
            {
                // Upgrading from a version before knownToolRawValues tracking was added.
            }
            else
                enabledRawValues = enabledRawValues.Concat(newToolRaws).ToList();
            Defaults.Set("enabledTools", enabledRawValues);
            Defaults.Set("knownToolRawValues", allKnownToolRawValues);
        }

        (AnnotationTool Tool, string Symbol, string Tip)[] tools =
        [
            (AnnotationTool.Select, "cursorarrow", L("Select & Move")),
            (AnnotationTool.Pencil, "scribble", L("Pencil (Draw)")),
            (AnnotationTool.Line, "line.diagonal", L("Line")),
            (AnnotationTool.Arrow, "arrow.up.right", L("Arrow")),
            (AnnotationTool.Rectangle, "rectangle", L("Rectangle")),
            (AnnotationTool.Ellipse, "oval", L("Ellipse")),
            (AnnotationTool.Marker, "highlighter", L("Marker")),
            (AnnotationTool.Text, "_custom.text", L("Text")),
            (AnnotationTool.Number, "1.circle.fill", L("Number")),
            (AnnotationTool.Pixelate, "_custom.checkerboard", L("Censor (Pixelate / Blur / Solid)")),
            (AnnotationTool.Highlight, "sun.max", L("Highlight (Spotlight)")),
            (AnnotationTool.Loupe, "magnifyingglass", L("Magnify (Loupe)")),
            (AnnotationTool.Stamp, "face.smiling", L("Stamp / Emoji")),
            (AnnotationTool.ColorSampler, "eyedropper", L("Color Picker")),
            (AnnotationTool.Measure, "ruler", L("Measure")),
        ];

        foreach (var (tool, symbol, tip) in tools)
        {
            if (enabledRawValues != null && !enabledRawValues.Contains((int)tool)) continue;
            buttons.Add(new ToolbarButton(ToolbarButtonAction.For(tool), symbol, tip) { IsSelected = tool == selectedTool });
        }

        // Color button
        buttons.Add(new ToolbarButton(ToolbarButtonAction.Color, null, L("Color")) { BgColor = selectedColor });

        // Undo / Redo
        buttons.Add(new ToolbarButton(ToolbarButtonAction.Undo, "arrow.uturn.backward", L("Undo")));
        buttons.Add(new ToolbarButton(ToolbarButtonAction.Redo, "arrow.uturn.forward", L("Redo")));

        var enabledActions = ToolbarActionPreferences.EnabledRawValuesAfterMigration();
        foreach (var action in ToolbarCustomActions.BottomToolbarActions)
        {
            if (!ToolbarActionPreferences.IsEnabled(action, enabledActions)) continue;
            var button = action.MakeToolbarButton(beautifyEnabled: beautifyEnabled, effectsActive: effectsActive, isRecording: isRecording);
            if (button != null) buttons.Add(button);
        }

        return buttons;
    }

    // Right toolbar items (output actions + cancel + delay)
    public static List<ToolbarButton> RightButtons(
        bool beautifyEnabled = false, int beautifyStyleIndex = 0, bool hasAnnotations = false,
        bool translateEnabled = false, bool isRecording = false, bool isEditorMode = false)
    {
        var buttons = new List<ToolbarButton>();

        // Recording setup mode — show start button + toggles, then return early
        if (isRecording)
        {
            buttons.Add(new ToolbarButton(ToolbarButtonAction.StartRecord, "record.circle", L("Start Recording")) { TintColor = MacColors.SystemRed });

            // Stop/cancel button to exit recording mode without starting
            buttons.Add(new ToolbarButton(ToolbarButtonAction.StopRecord, "xmark", L("Cancel Recording")));

            bool mouseHighlightOn = Defaults.Bool("recordMouseHighlight");
            buttons.Add(new ToolbarButton(ToolbarButtonAction.MouseHighlight, "cursorarrow.click.2", L("Highlight Mouse Clicks")) { IsSelected = mouseHighlightOn });

            bool keystrokesOn = Defaults.Bool("recordKeystroke");
            buttons.Add(new ToolbarButton(ToolbarButtonAction.ShowKeystrokes, "keyboard", L("Show Keystrokes")) { IsSelected = keystrokesOn, HasContextMenu = true });

            bool audioOn = Defaults.Bool("recordSystemAudio");
            buttons.Add(new ToolbarButton(ToolbarButtonAction.SystemAudio, audioOn ? "speaker.wave.2.fill" : "speaker.slash", L("Record System Audio")) { IsSelected = audioOn });

            bool micOn = Defaults.Bool("recordMicAudio");
            buttons.Add(new ToolbarButton(ToolbarButtonAction.MicAudio, micOn ? "mic.fill" : "mic.slash", L("Record Microphone")) { IsSelected = micOn, HasContextMenu = true });

            bool webcamOn = Defaults.Bool("recordWebcam");
            buttons.Add(new ToolbarButton(ToolbarButtonAction.Webcam, webcamOn ? "web.camera.fill" : "web.camera", L("Webcam Overlay")) { IsSelected = webcamOn, HasContextMenu = true });

            // Recording settings gear
            buttons.Add(new ToolbarButton(ToolbarButtonAction.RecordSettings, "gearshape", L("Recording Settings")));

            // Allow moving the selection before starting
            buttons.Add(new ToolbarButton(ToolbarButtonAction.MoveSelection, "arrow.up.and.down.and.arrow.left.and.right", L("Move Selection")));

            return buttons;
        }

        var enabledActions = ToolbarActionPreferences.EnabledRawValuesAfterMigration();

        // Cancel, move-selection, editor — not shown in editor window
        if (!isEditorMode)
        {
            buttons.Add(new ToolbarButton(ToolbarButtonAction.Cancel, "xmark", L("Cancel")));
            buttons.Add(new ToolbarButton(ToolbarButtonAction.MoveSelection, "arrow.up.and.down.and.arrow.left.and.right", L("Move Selection")));
            buttons.Add(new ToolbarButton(ToolbarButtonAction.Detach, "arrow.up.forward.app", L("Open in Editor Window")));
        }
        // Copy and save are always present
        buttons.Add(new ToolbarButton(ToolbarButtonAction.Copy, "doc.on.doc", L("Copy")));
        string saveTooltip = SaveActionPreference.Current switch
        {
            SaveActionPreference.SaveToFolder => $"{L("Save to")} {Path.GetFileName(SaveDirectoryAccess.DisplayPath.TrimEnd('\\', '/'))}",
            _ => L("Ask where to save"),
        };
        buttons.Add(new ToolbarButton(ToolbarButtonAction.Save, "square.and.arrow.down.fill", saveTooltip) { HasContextMenu = true });

        foreach (var action in ToolbarCustomActions.RightToolbarActions)
        {
            if (!ToolbarActionPreferences.IsEnabled(action, enabledActions)) continue;
            var button = action.MakeToolbarButton(translateEnabled: translateEnabled, isRecording: isRecording, isEditorMode: isEditorMode);
            if (button != null) buttons.Add(button);
        }

        return buttons;
    }
}
