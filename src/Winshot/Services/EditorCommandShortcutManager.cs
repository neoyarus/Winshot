using System.Text.Json.Serialization;

namespace Winshot;

public static class EditorCommandShortcutManager
{
    public enum Action { Undo, Redo }

    /// <summary>JSON data with a Win32 MOD_* mask in modifiersRawValue.</summary>
    public readonly record struct Shortcut
    {
        [JsonPropertyName("character")]
        public string Character { get; }
        [JsonPropertyName("modifiersRawValue")]
        public uint ModifiersRawValue { get; }
        [JsonIgnore]
        public ModifierKeys Modifiers => GlobalHotkeys.ToWpf((GlobalHotkeys.Modifiers)ModifiersRawValue);

        public Shortcut(string character, ModifierKeys modifiers) :
            this(character, (uint)GlobalHotkeys.FromWpf(modifiers)) { }

        [JsonConstructor]
        public Shortcut(string character, uint modifiersRawValue)
        {
            Character = character?.ToLowerInvariant() ?? "";
            ModifiersRawValue = modifiersRawValue & (uint)HotkeyManager.BindingModifiers;
        }
    }

    private static readonly Action[] Actions = Enum.GetValues<Action>();
    private static string DefaultsKey(Action action) => "editorCommandShortcuts." + action.ToString().ToLowerInvariant();

    internal static List<Shortcut> DefaultShortcuts(Action action) => action switch
    {
        Action.Undo => [new("z", ModifierKeys.Control)],
        Action.Redo => [new("z", ModifierKeys.Control | ModifierKeys.Shift), new("y", ModifierKeys.Control)],
        _ => [],
    };

    public static List<Shortcut> Shortcuts(Action action)
    {
        var data = Defaults.Data(DefaultsKey(action));
        if (data != null)
        {
            try
            {
                if (JsonNode.Parse(data) is JsonArray array)
                {
                    List<Shortcut> shortcuts = [];
                    foreach (var item in array.OfType<JsonObject>())
                    {
                        try
                        {
                            var shortcut = item.Deserialize<Shortcut>(JsonOptions.Lenient);
                            if (IsValid(shortcut)) shortcuts.Add(shortcut);
                        }
                        catch (JsonException) { }
                    }
                    if (array.Count == 0 || shortcuts.Count != 0) return shortcuts;
                }
            }
            catch (JsonException) { }
        }
        return DefaultShortcuts(action);
    }

    private static bool IsValid(Shortcut shortcut) =>
        shortcut.Character != null && KeyboardShortcutMatcher.Normalize(shortcut.Character) != null &&
        shortcut.Modifiers != ModifierKeys.None;

    private static void Save(Action action, List<Shortcut> shortcuts) =>
        Defaults.Set(DefaultsKey(action), JsonSerializer.SerializeToUtf8Bytes(shortcuts, JsonOptions.Lenient));

    public static void SetShortcut(Shortcut shortcut, Action action)
    {
        if (!IsValid(shortcut)) return;
        foreach (var other in Actions)
        {
            if (other == action) continue;
            var existing = Shortcuts(other);
            if (existing.RemoveAll(s => s == shortcut) > 0) Save(other, existing);
        }
        Save(action, [shortcut]);
    }

    /// <summary>Sets the chord at <paramref name="index"/> (adds one past the end), taking it from the other action.</summary>
    public static void SetShortcut(Shortcut shortcut, Action action, int index)
    {
        if (!IsValid(shortcut)) return;
        var mine = Shortcuts(action);
        int existing = mine.IndexOf(shortcut);
        if (existing >= 0 && existing != index) return;
        foreach (var other in Actions)
        {
            if (other == action) continue;
            var theirs = Shortcuts(other);
            if (theirs.RemoveAll(s => s == shortcut) > 0) Save(other, theirs);
        }
        if (index >= 0 && index < mine.Count) mine[index] = shortcut;
        else mine.Add(shortcut);
        Save(action, mine);
    }

    public static void RemoveShortcut(Action action, int index)
    {
        var shortcuts = Shortcuts(action);
        if (index < 0 || index >= shortcuts.Count) return;
        shortcuts.RemoveAt(index);
        Save(action, shortcuts);
    }

    public static bool IsDefault(Action action) => Shortcuts(action).SequenceEqual(DefaultShortcuts(action));

    public static void Disable(Action action) => Save(action, []);
    public static void Reset(Action action) => Defaults.Remove(DefaultsKey(action));

    public static Action? ActionFor(KeyEventArgs e) =>
        ActionFor(KeyboardShortcutMatcher.SemanticCharacter(e), KeyboardShortcutMatcher.Modifiers(e));

    public static Action? ActionFor(string? character, ModifierKeys modifiers)
    {
        if (character == null) return null;
        foreach (var action in Actions)
        foreach (var shortcut in Shortcuts(action))
            if (KeyboardShortcutMatcher.Matches(character, modifiers, shortcut.Character, shortcut.Modifiers))
                return action;
        return null;
    }

    public static string DisplayString(Action action)
    {
        var shortcuts = Shortcuts(action);
        return shortcuts.Count == 0 ? L("None") : string.Join(" / ", shortcuts.Select(DisplayString));
    }

    public static string? MenuShortcut(Action action) =>
        Shortcuts(action) is [var primary, ..] ? DisplayString(primary) : null;

    public static void ApplyPrimaryMenuShortcut(Action action, NativeMenuItem item) =>
        item.Shortcut = MenuShortcut(action);

    internal static string DisplayString(Shortcut shortcut) => PlatformText.ShortcutDisplay(
        shortcut.Modifiers, shortcut.Character == " " ? L("Space") : shortcut.Character.ToUpperInvariant());
}

public static class EditorCommandActionExtensions
{
    extension(EditorCommandShortcutManager.Action action)
    {
        public string Label => action == EditorCommandShortcutManager.Action.Undo ? L("Undo") : L("Redo");
    }
}
