namespace Winshot;

public static class ToolShortcutManager
{
    public enum Action
    {
        Select, Pencil, Arrow, Line, Rectangle, Ellipse, Marker, Text, Number, Censor, Highlight,
        ColorSampler, Stamp, Measure, Loupe, MoveSelection, AdjustSelection, OpenInEditor, Pin,
#if !OFFLINE
        Upload,
#endif
        Copy, Save, OCR, ScrollCapture, Beautify, InvertColors, RemoveBackground, Translate,
    }

    private const string DefaultsKey = "overlayToolShortcuts";

    private sealed record Binding(Action Action, Func<string> Label, string DefaultKey, ToolbarButtonAction ToolbarAction);

    private static readonly Binding[] Bindings =
    [
        new(Action.Select, () => L("Select & Move"), "v", ToolbarButtonAction.For(AnnotationTool.Select)),
        new(Action.Pencil, () => L("Pencil"), "p", ToolbarButtonAction.For(AnnotationTool.Pencil)),
        new(Action.Arrow, () => L("Arrow"), "a", ToolbarButtonAction.For(AnnotationTool.Arrow)),
        new(Action.Line, () => L("Line"), "l", ToolbarButtonAction.For(AnnotationTool.Line)),
        new(Action.Rectangle, () => L("Rectangle"), "r", ToolbarButtonAction.For(AnnotationTool.Rectangle)),
        new(Action.Ellipse, () => L("Ellipse"), "o", ToolbarButtonAction.For(AnnotationTool.Ellipse)),
        new(Action.Marker, () => L("Marker"), "m", ToolbarButtonAction.For(AnnotationTool.Marker)),
        new(Action.Text, () => L("Text"), "t", ToolbarButtonAction.For(AnnotationTool.Text)),
        new(Action.Number, () => L("Number"), "n", ToolbarButtonAction.For(AnnotationTool.Number)),
        new(Action.Censor, () => L("Censor"), "b", ToolbarButtonAction.For(AnnotationTool.Pixelate)),
        new(Action.Highlight, () => L("Highlight"), "h", ToolbarButtonAction.For(AnnotationTool.Highlight)),
        new(Action.ColorSampler, () => L("Color Picker"), "i", ToolbarButtonAction.For(AnnotationTool.ColorSampler)),
        new(Action.Stamp, () => L("Stamp"), "g", ToolbarButtonAction.For(AnnotationTool.Stamp)),
        new(Action.Measure, () => L("Measure"), "", ToolbarButtonAction.For(AnnotationTool.Measure)),
        new(Action.Loupe, () => L("Loupe"), "", ToolbarButtonAction.For(AnnotationTool.Loupe)),
        new(Action.MoveSelection, () => L("Move Selection"), " ", ToolbarButtonAction.MoveSelection),
        new(Action.AdjustSelection, () => L("Auto-Adjust Selection"), "s", ToolbarButtonAction.AdjustSelection),
        new(Action.OpenInEditor, () => L("Open in Editor"), "e", ToolbarButtonAction.Detach),
        new(Action.Pin, () => L("Pin"), "f", ToolbarButtonAction.Pin),
#if !OFFLINE
        new(Action.Upload, () => L("Upload"), "u", ToolbarButtonAction.Upload),
#endif
        new(Action.Copy, () => L("Copy"), "", ToolbarButtonAction.Copy),
        new(Action.Save, () => L("Save"), "", ToolbarButtonAction.Save),
        new(Action.OCR, () => L("OCR & QR"), "", ToolbarButtonAction.Ocr),
        new(Action.ScrollCapture, () => L("Scroll Capture"), "", ToolbarButtonAction.ScrollCapture),
        new(Action.Beautify, () => L("Beautify"), "", ToolbarButtonAction.Beautify),
        new(Action.InvertColors, () => L("Invert Colors"), "", ToolbarButtonAction.InvertColors),
        new(Action.RemoveBackground, () => L("Remove Background"), "", ToolbarButtonAction.RemoveBackground),
        new(Action.Translate, () => L("Translate"), "", ToolbarButtonAction.Translate),
    ];
    private static readonly Dictionary<Action, Binding> ByAction = Bindings.ToDictionary(b => b.Action);
    private static readonly Dictionary<ToolbarButtonAction, Action> ByToolbarAction =
        Bindings.ToDictionary(b => b.ToolbarAction, b => b.Action);

    private static readonly object Sync = new();
    private static Dictionary<string, ToolbarButtonAction>? _cachedLookup;
    private static string? _cachedStore;

    static ToolShortcutManager()
    {
        Defaults.Changed += key =>
        {
            if (key == DefaultsKey) Invalidate();
        };
        AppNotifications.Observe(Defaults.DidChangeNotification, key =>
        {
            if (key == null) Invalidate();
        });
    }

    private static void Invalidate()
    {
        lock (Sync) _cachedLookup = null;
    }

    internal static string Label(Action action) => ByAction[action].Label();
    internal static string DefaultKey(Action action) => ByAction[action].DefaultKey;
    internal static ToolbarButtonAction ToolbarAction(Action action) => ByAction[action].ToolbarAction;
    private static string RawValue(Action action) => JsonNamingPolicy.CamelCase.ConvertName(action.ToString());

    private static string Key(Action action, JsonObject? settings)
    {
        if (settings?[RawValue(action)] is JsonValue value && value.TryGetValue<string>(out var key))
            return key.Length == 0 ? "" : KeyboardShortcutMatcher.Normalize(key) ?? DefaultKey(action);
        return DefaultKey(action);
    }

    public static string Key(Action action) => Key(action, Defaults.Json(DefaultsKey) as JsonObject);

    public static bool IsDefault(Action action) => Key(action) == DefaultKey(action);

    public static void SetKey(string key, Action action)
    {
        lock (Sync)
        {
            var settings = Defaults.Json(DefaultsKey) as JsonObject ?? new JsonObject();
            settings[RawValue(action)] = key;
            Defaults.SetNode(DefaultsKey, settings);
        }
    }

    public static ToolbarButtonAction? LookupAction(string character)
    {
        lock (Sync)
        {
            if (_cachedLookup == null || _cachedStore != Defaults.FilePath)
            {
                var lookup = new Dictionary<string, ToolbarButtonAction>();
                var settings = Defaults.Json(DefaultsKey) as JsonObject;
                foreach (var binding in Bindings)
                {
                    var key = Key(binding.Action, settings);
                    if (key.Length != 0) lookup[key] = binding.ToolbarAction;
                }
                _cachedLookup = lookup;
                _cachedStore = Defaults.FilePath;
            }
            return _cachedLookup.GetValueOrDefault(character);
        }
    }

    public static Action? ActionFor(KeyEventArgs e)
    {
        if ((KeyboardShortcutMatcher.Modifiers(e) & ~ModifierKeys.Shift) != 0) return null;
        foreach (var candidate in KeyboardShortcutMatcher.ToolCharacters(e))
            if (LookupAction(candidate) is { } toolbarAction) return ByToolbarAction[toolbarAction];
        return null;
    }

    public static string DisplayString(Action action)
    {
        var key = Key(action);
        return key switch { " " => L("Space"), "" => L("None"), _ => key.ToUpperInvariant() };
    }

    public static string? TooltipShortcut(ToolbarButtonAction toolbarAction)
    {
        if (toolbarAction == ToolbarButtonAction.Undo)
            return EditorCommandShortcutManager.DisplayString(EditorCommandShortcutManager.Action.Undo);
        if (toolbarAction == ToolbarButtonAction.Redo)
            return EditorCommandShortcutManager.DisplayString(EditorCommandShortcutManager.Action.Redo);
        if (toolbarAction == ToolbarButtonAction.Loupe) toolbarAction = ToolbarButtonAction.For(AnnotationTool.Loupe);
        if (!ByToolbarAction.TryGetValue(toolbarAction, out var action)) return null;
        var key = Key(action);
        return key switch { " " => L("Space"), "" => null, _ => key };
    }
}

public static class ToolShortcutActionExtensions
{
    extension(ToolShortcutManager.Action action)
    {
        public string Label => ToolShortcutManager.Label(action);
        public string DefaultKey => ToolShortcutManager.DefaultKey(action);
    }
}
