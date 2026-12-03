using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.ExceptionServices;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Threading;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Threading;
using Chord = Winshot.EditorCommandShortcutManager.Shortcut;
using Command = Winshot.EditorCommandShortcutManager.Action;
using Mods = Winshot.GlobalHotkeys.Modifiers;
using Slot = Winshot.HotkeyManager.HotkeySlot;
using Tool = Winshot.ToolShortcutManager.Action;

namespace Winshot.Tests;

[CollectionDefinition("Shortcut defaults", DisableParallelization = true)]
public sealed class ShortcutDefaultsCollection { }

public abstract class ShortcutDefaultsTest : IDisposable
{
    private readonly string _originalStore;
    private readonly DirectoryInfo _directory;

    protected ShortcutDefaultsTest()
    {
        Defaults.Flush();
        _originalStore = Defaults.FilePath;
        _directory = Directory.CreateTempSubdirectory("winshot-shortcuts-");
        Defaults.UseStore(Path.Combine(_directory.FullName, "settings.json"));
    }

    public void Dispose()
    {
        string testStore = Defaults.FilePath;
        Defaults.Flush();
        Defaults.UseStore(_originalStore);
        File.Delete(testStore);
        _directory.Delete();
    }
}

public class KeyboardShortcutMatcherTests
{
    [Theory]
    [InlineData("z", ModifierKeys.Control, "z", ModifierKeys.Control, true)]
    [InlineData("Z", ModifierKeys.Control | ModifierKeys.Shift, "z", ModifierKeys.Control | ModifierKeys.Shift, true)]
    [InlineData("z", ModifierKeys.Control | ModifierKeys.Shift, "z", ModifierKeys.Control, false)]
    [InlineData("y", ModifierKeys.Control, "z", ModifierKeys.Control, false)]
    [InlineData("y", ModifierKeys.Control, "y", ModifierKeys.Control, true)]
    [InlineData("z", ModifierKeys.Control | (ModifierKeys)16, "z", ModifierKeys.Control, true)]
    [InlineData("ab", ModifierKeys.None, "ab", ModifierKeys.None, false)]
    [InlineData("\t", ModifierKeys.None, "\t", ModifierKeys.None, false)]
    [InlineData("\r", ModifierKeys.None, "\r", ModifierKeys.None, false)]
    [InlineData("\n", ModifierKeys.None, "\n", ModifierKeys.None, false)]
    [InlineData("\u001b", ModifierKeys.None, "\u001b", ModifierKeys.None, false)]
    [InlineData("\0", ModifierKeys.None, "\0", ModifierKeys.None, false)]
    [InlineData(null, ModifierKeys.None, "", ModifierKeys.None, false)]
    public void MatchUsesOnePrintableCharacterAndTheExactModifierFlags(
        string? actual, ModifierKeys actualModifiers, string expected, ModifierKeys expectedModifiers, bool matches) =>
        Assert.Equal(matches, KeyboardShortcutMatcher.Matches(actual, actualModifiers, expected, expectedModifiers));

    [Fact]
    public void NativeWpfKeyEventsUseTheCurrentLayout()
    {
        RunSta(() =>
        {
            using var source = new HwndSource(new HwndSourceParameters("KeyboardShortcutMatcherTests"));
            var characterEvent = new KeyEventArgs(Keyboard.PrimaryDevice, source, 0, Key.R)
            {
                RoutedEvent = Keyboard.KeyDownEvent,
            };
            var direct = KeyboardShortcutMatcher.CurrentLayoutCharacter('R');
            Assert.NotNull(direct);
            var toolCharacters = KeyboardShortcutMatcher.ToolCharacters(characterEvent);
            Assert.Contains(direct, toolCharacters);
            Assert.Contains(toolCharacters, c => c.Length == 1 && char.IsAscii(c[0]));
            var semantic = KeyboardShortcutMatcher.SemanticCharacter(characterEvent);
            Assert.True(KeyboardShortcutMatcher.Matches(characterEvent, semantic!, ModifierKeys.None));

            foreach (var key in new[] { Key.Escape, Key.Tab, Key.Return, Key.F1 })
            {
                var nonCharacter = new KeyEventArgs(Keyboard.PrimaryDevice, source, 0, key);
                Assert.Null(KeyboardShortcutMatcher.SemanticCharacter(nonCharacter));
                Assert.Empty(KeyboardShortcutMatcher.ToolCharacters(nonCharacter));
            }
        });
    }

    internal static void RunSta(Action run)
    {
        ExceptionDispatchInfo? failure = null;
        var thread = new Thread(() =>
        {
            try { run(); }
            catch (Exception ex) { failure = ExceptionDispatchInfo.Capture(ex); }
            finally { Dispatcher.CurrentDispatcher.InvokeShutdown(); }
        });
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        thread.Join();
        failure?.Throw();
    }
}

[Collection("Shortcut defaults")]
public class EditorCommandShortcutTests : ShortcutDefaultsTest
{
    private const string UndoKey = "editorCommandShortcuts.undo";
    private const string RedoKey = "editorCommandShortcuts.redo";
    private static readonly Chord Undo = new("z", ModifierKeys.Control);
    private static readonly Chord Redo = new("z", ModifierKeys.Control | ModifierKeys.Shift);
    private static readonly Chord AlternateRedo = new("y", ModifierKeys.Control);

    [Fact]
    public void DefaultUndoAndRedoChordsRoundTrip()
    {
        Assert.Equal([Undo], EditorCommandShortcutManager.Shortcuts(Command.Undo));
        Assert.Equal([Redo, AlternateRedo], EditorCommandShortcutManager.Shortcuts(Command.Redo));
    }

    [Theory]
    [InlineData("z", ModifierKeys.Control, Command.Undo)]
    [InlineData("z", ModifierKeys.Control | ModifierKeys.Shift, Command.Redo)]
    [InlineData("y", ModifierKeys.Control, Command.Redo)]
    [InlineData("q", ModifierKeys.Control | ModifierKeys.Alt, null)]
    public void DefaultChordsResolveToTheirActions(string key, ModifierKeys modifiers, Command? action) =>
        Assert.Equal(action, EditorCommandShortcutManager.ActionFor(key, modifiers));

    [Fact]
    public void StoredChordsNormalizeCaseAndIgnoreOtherModifiers()
    {
        var shortcut = new Chord("K", ModifierKeys.Control | ModifierKeys.Alt | (ModifierKeys)16);
        EditorCommandShortcutManager.SetShortcut(shortcut, Command.Redo);
        Assert.Equal([new Chord("k", ModifierKeys.Control | ModifierKeys.Alt)], EditorCommandShortcutManager.Shortcuts(Command.Redo));
        using var data = JsonDocument.Parse(Defaults.Data(RedoKey)!);
        var record = data.RootElement[0];
        Assert.Equal("k", record.GetProperty("character").GetString());
        Assert.Equal((uint)(Mods.Control | Mods.Alt), record.GetProperty("modifiersRawValue").GetUInt32());
    }

    [Fact]
    public void RebindingReplacesOwnChordsAndTakesTheChordFromTheOtherAction()
    {
        EditorCommandShortcutManager.SetShortcut(Undo, Command.Redo);
        Assert.Empty(EditorCommandShortcutManager.Shortcuts(Command.Undo));
        Assert.Equal([Undo], EditorCommandShortcutManager.Shortcuts(Command.Redo));
        Assert.Equal(Command.Redo, EditorCommandShortcutManager.ActionFor("z", ModifierKeys.Control));
        Assert.Null(EditorCommandShortcutManager.ActionFor("z", ModifierKeys.Control | ModifierKeys.Shift));
    }

    [Fact]
    public void DisablingKeepsAnEmptyBindingUntilReset()
    {
        EditorCommandShortcutManager.Disable(Command.Undo);
        Assert.Empty(EditorCommandShortcutManager.Shortcuts(Command.Undo));
        Assert.Null(EditorCommandShortcutManager.ActionFor("z", ModifierKeys.Control));
        EditorCommandShortcutManager.Reset(Command.Undo);
        Assert.Equal([Undo], EditorCommandShortcutManager.Shortcuts(Command.Undo));
    }

    [Fact]
    public void InvalidSavedSettingsFallBackWithoutDiscardingValidArrayEntries()
    {
        Defaults.Set(UndoKey, "not json"u8.ToArray());
        Assert.Equal([Undo], EditorCommandShortcutManager.Shortcuts(Command.Undo));
        Defaults.Set(UndoKey, """[false, {"character":"n","modifiersRawValue":2}, {"character":45}]"""u8.ToArray());
        Assert.Equal([new Chord("n", ModifierKeys.Control)], EditorCommandShortcutManager.Shortcuts(Command.Undo));
    }

    [Fact]
    public void EachRedoChordCanBeChangedOrRemovedOnItsOwn()
    {
        var other = new Chord("r", ModifierKeys.Control);
        EditorCommandShortcutManager.SetShortcut(other, Command.Redo, 1);
        Assert.Equal([Redo, other], EditorCommandShortcutManager.Shortcuts(Command.Redo));
        Assert.False(EditorCommandShortcutManager.IsDefault(Command.Redo));
        // Taking Undo's chord for a new Redo slot leaves Undo empty; an existing chord isn't added twice.
        EditorCommandShortcutManager.SetShortcut(Undo, Command.Redo, 2);
        EditorCommandShortcutManager.SetShortcut(Redo, Command.Redo, 1);
        Assert.Equal([Redo, other, Undo], EditorCommandShortcutManager.Shortcuts(Command.Redo));
        Assert.Empty(EditorCommandShortcutManager.Shortcuts(Command.Undo));
        EditorCommandShortcutManager.RemoveShortcut(Command.Redo, 0);
        Assert.Equal([other, Undo], EditorCommandShortcutManager.Shortcuts(Command.Redo));
        EditorCommandShortcutManager.Reset(Command.Redo);
        EditorCommandShortcutManager.Reset(Command.Undo);
        Assert.True(EditorCommandShortcutManager.IsDefault(Command.Redo));
        Assert.True(EditorCommandShortcutManager.IsDefault(Command.Undo));
    }

    [Fact]
    public void DisplayAndMenuUseTheConfiguredChords()
    {
        Assert.Equal("Ctrl+Shift+Z / Ctrl+Y", EditorCommandShortcutManager.DisplayString(Command.Redo));
        var item = new NativeMenuItem();
        EditorCommandShortcutManager.ApplyPrimaryMenuShortcut(Command.Redo, item);
        Assert.Equal("Ctrl+Shift+Z", item.Shortcut);
        EditorCommandShortcutManager.Disable(Command.Redo);
        EditorCommandShortcutManager.ApplyPrimaryMenuShortcut(Command.Redo, item);
        Assert.Null(item.Shortcut);
    }
}

[Collection("Shortcut defaults")]
public class ToolShortcutTests : ShortcutDefaultsTest
{
    [Fact]
    public void DefaultKeysAreDocumentedAndUnique()
    {
        var keys = new Dictionary<Tool, string>
        {
            [Tool.Select] = "v", [Tool.Pencil] = "p", [Tool.Arrow] = "a", [Tool.Line] = "l",
            [Tool.Rectangle] = "r", [Tool.Ellipse] = "o", [Tool.Marker] = "m", [Tool.Text] = "t",
            [Tool.Number] = "n", [Tool.Censor] = "b", [Tool.Highlight] = "h", [Tool.ColorSampler] = "i",
            [Tool.Stamp] = "g", [Tool.AdjustSelection] = "s", [Tool.MoveSelection] = " ",
            [Tool.OpenInEditor] = "e", [Tool.Pin] = "f",
#if !OFFLINE
            [Tool.Upload] = "u",
#endif
        };
        foreach (var action in Enum.GetValues<Tool>())
        {
            Assert.Equal(keys.GetValueOrDefault(action, ""), ToolShortcutManager.Key(action));
            Assert.NotEmpty(action.Label);
        }
        Assert.Equal(keys.Count, keys.Values.Distinct().Count());
    }

    [Fact]
    public void SettingAKeyChangesTheLookupAndTheTooltip()
    {
        var pencil = ToolbarButtonAction.For(AnnotationTool.Pencil);
        Assert.Equal(pencil, ToolShortcutManager.LookupAction("p"));
        Assert.True(ToolShortcutManager.IsDefault(Tool.Pencil));
        ToolShortcutManager.SetKey("j", Tool.Pencil);
        Assert.False(ToolShortcutManager.IsDefault(Tool.Pencil));
        Assert.Equal("j", ToolShortcutManager.Key(Tool.Pencil));
        Assert.Equal(pencil, ToolShortcutManager.LookupAction("j"));
        Assert.Null(ToolShortcutManager.LookupAction("p"));
        Assert.Equal("j", ToolShortcutManager.TooltipShortcut(pencil));
    }

    [Fact]
    public void EmptyBindingsDisableLookupAndDisplayNone()
    {
        ToolShortcutManager.SetKey("", Tool.Rectangle);
        Assert.Equal("", ToolShortcutManager.Key(Tool.Rectangle));
        Assert.Null(ToolShortcutManager.LookupAction(""));
        Assert.Null(ToolShortcutManager.LookupAction("r"));
        Assert.Null(ToolShortcutManager.LookupAction("~"));
        Assert.Equal(Localization.L("None"), ToolShortcutManager.DisplayString(Tool.Rectangle));
        Assert.Equal(Localization.L("Space"), ToolShortcutManager.DisplayString(Tool.MoveSelection));
        Assert.Equal("P", ToolShortcutManager.DisplayString(Tool.Pencil));
    }

    [Fact]
    public void LaterActionsWinADuplicateAndSettingsImportInvalidatesTheCache()
    {
        ToolShortcutManager.SetKey("v", Tool.Arrow);
        Assert.Equal(ToolbarButtonAction.For(AnnotationTool.Arrow), ToolShortcutManager.LookupAction("v"));
        Defaults.ReplaceAll(new());
        Assert.Equal(ToolbarButtonAction.For(AnnotationTool.Select), ToolShortcutManager.LookupAction("v"));
    }
}

[Collection("Shortcut defaults")]
public class HotkeyManagerTests : ShortcutDefaultsTest
{
    private const Mods DefaultModifiers = Mods.Control | Mods.Shift;
    private const Mods WinShift = Mods.Win | Mods.Shift;

    [Fact]
    public void SlotsHaveUniqueKeysAndReadableLabels()
    {
        var slots = Enum.GetValues<Slot>();
        var keys = slots.SelectMany(s => new[] { s.KeyCodeKey, s.ModifiersKey, s.DisabledKey }).ToArray();
        Assert.Equal(keys.Length, keys.Distinct().Count());
        Assert.Equal("hotkeyKeyCode", Slot.CaptureArea.KeyCodeKey);
        Assert.Equal("hotkeyRecordFullScreenModifiers", Slot.RecordScreen.ModifiersKey);
        Assert.Equal("hotkeyDisabled_13", Slot.RecordGIF.DisabledKey);
        foreach (var slot in slots)
        {
            Assert.NotEmpty(slot.Label);
            Assert.NotEmpty(HotkeyManager.DisplayString(slot));
        }
    }

    [Fact]
    public void DefaultsAreReadableAndDistinct()
    {
        var bindings = new Dictionary<Slot, uint>
        {
            [Slot.CaptureArea] = 'X', [Slot.CaptureFullScreen] = 'F', [Slot.RecordArea] = 'R',
            [Slot.HistoryOverlay] = 'H', [Slot.CaptureOCR] = 'T', [Slot.QuickCapture] = 'S',
        };
        HotkeyManager.ResolveDuplicateHotkeys();
        foreach (var slot in Enum.GetValues<Slot>())
        {
            var expected = bindings.TryGetValue(slot, out uint key) ? (key, DefaultModifiers) : (0u, Mods.None);
            Assert.Equal(expected, HotkeyManager.ReadHotkey(slot));
        }
    }

    [Fact]
    public void SavingRoundTripsWindowsVkAndModsAndReenablesADisabledSlot()
    {
        var slot = Slot.CaptureArea;
        HotkeyManager.DisableHotkey(slot);
        Assert.Equal((0u, Mods.None), HotkeyManager.ReadHotkey(slot));
        Assert.Null(HotkeyManager.MenuShortcut(slot));
        HotkeyManager.SaveHotkey(slot, 0x83, Mods.Alt);
        Assert.Equal((0x83u, Mods.Alt), HotkeyManager.ReadHotkey(slot));
        Assert.Equal(0x83, Defaults.Integer(slot.KeyCodeKey));
        Assert.Equal(1, Defaults.Integer(slot.ModifiersKey));
        var item = new NativeMenuItem();
        HotkeyManager.ApplyMenuShortcut(slot, item);
        Assert.Equal("Alt+F20", item.Shortcut);
    }

    [Fact]
    public void AssignmentTakesAStoredOrDefaultBindingFromTheOldSlot()
    {
        HotkeyManager.SaveHotkey(Slot.CaptureLastArea, 0x83, Mods.Alt);
        Assert.Equal([Slot.CaptureLastArea], HotkeyManager.AssignHotkey(Slot.ClearHistory, 0x83, Mods.Alt));
        Assert.Equal((0u, Mods.None), HotkeyManager.ReadHotkey(Slot.CaptureLastArea));
        Assert.Equal([Slot.CaptureArea], HotkeyManager.AssignHotkey(Slot.CaptureLastArea, 'X', DefaultModifiers));
        Assert.Equal([(0x2Cu, Mods.None), ((uint)'S', WinShift)], HotkeyManager.ReadHotkeys(Slot.CaptureArea));
        Assert.Equal([Slot.CaptureLastArea], HotkeyManager.AssignHotkey(Slot.CaptureArea, 'X', DefaultModifiers));
        Assert.Equal([((uint)'X', DefaultModifiers)], HotkeyManager.ReadHotkeys(Slot.CaptureArea));
    }

    [Fact]
    public void CaptureAreaTakesOverPrintScreenAndWinShiftSByDefault()
    {
        List<(uint, Mods)> expected = [((uint)'X', DefaultModifiers), (0x2Cu, Mods.None), ((uint)'S', WinShift)];
        Assert.Equal(expected, HotkeyManager.ReadHotkeys(Slot.CaptureArea));
        Assert.Equal(expected, HotkeyManager.DefaultHotkeys(Slot.CaptureArea));
        Assert.True(HotkeyManager.IsDefault(Slot.CaptureArea));
        Assert.Equal("Ctrl+Shift+X", HotkeyManager.MenuShortcut(Slot.CaptureArea));
        Assert.False(Defaults.Has(Slot.CaptureArea.KeyCodeKey));

        // Saving the same three explicitly (as 1.0.4 users did by hand) still counts as the default.
        HotkeyManager.SaveHotkeys(Slot.CaptureArea, expected);
        Assert.True(HotkeyManager.IsDefault(Slot.CaptureArea));
        Assert.Equal(expected, HotkeyManager.ReadHotkeys(Slot.CaptureArea));
    }

    [Fact]
    public void AShortcutTheUserGaveAnotherActionWinsOverADefault()
    {
        HotkeyManager.SaveHotkey(Slot.CaptureFullScreen, 0x2C, Mods.None);
        HotkeyManager.ResolveDuplicateHotkeys();
        Assert.Equal([(0x2Cu, Mods.None)], HotkeyManager.ReadHotkeys(Slot.CaptureFullScreen));
        Assert.Equal([((uint)'X', DefaultModifiers), ((uint)'S', WinShift)], HotkeyManager.ReadHotkeys(Slot.CaptureArea));
        Assert.False(HotkeyManager.IsDefault(Slot.CaptureArea));
        Assert.False(Defaults.Has(Slot.CaptureArea.KeyCodeKey));

        // Resetting Capture Area takes PrtScn back.
        Assert.Equal([Slot.CaptureFullScreen], HotkeyManager.ResetHotkeys(Slot.CaptureArea));
        Assert.Empty(HotkeyManager.ReadHotkeys(Slot.CaptureFullScreen));
        Assert.Equal(HotkeyManager.DefaultHotkeys(Slot.CaptureArea), HotkeyManager.ReadHotkeys(Slot.CaptureArea));
        Assert.True(HotkeyManager.IsDefault(Slot.CaptureArea));
    }

    [Fact]
    public void TheDefaultsOfAllActionsAreArmedTogether()
    {
        var armed = new List<(uint KeyCode, Mods Modifiers)>();
        int id = 0;
        var manager = new HotkeyManager((key, mods, _) =>
        {
            armed.Add((key, mods));
            return ++id;
        }, _ => { });
        Action none = () => { };
        manager.RegisterAll(none, none, none, none, none, none, none, none, none, none, none, none, none);
        Assert.Equal(8, armed.Count);
        Assert.Equal(armed.Count, armed.Distinct().Count());
        Assert.Contains((0x2Cu, Mods.None), armed);
        Assert.Contains(((uint)'S', WinShift), armed);
        Assert.Contains(((uint)'S', DefaultModifiers), armed);
    }

    [Fact]
    public void ResettingAnUnboundSlotLeavesTheOtherUnboundSlotsAlone()
    {
        HotkeyManager.AssignHotkey(Slot.ClearHistory, 0x83, Mods.Alt);
        Assert.Empty(HotkeyManager.AssignHotkey(Slot.ClearHistory, 0, Mods.None));
        Assert.Equal((0u, Mods.None), HotkeyManager.ReadHotkey(Slot.ClearHistory));
        Assert.False(Defaults.Has(Slot.ScrollCapture.DisabledKey));
    }

    [Fact]
    public void ImportDuplicatesKeepTheFirstSlotAndDifferentModifiersSurvive()
    {
        foreach (var slot in new[] { Slot.CaptureArea, Slot.HistoryOverlay, Slot.CaptureLastArea })
            HotkeyManager.SaveHotkey(slot, 0x81, Mods.Alt);
        HotkeyManager.SaveHotkey(Slot.QuickCapture, 0x81, Mods.Control);
        HotkeyManager.ResolveDuplicateHotkeys();
        Assert.Equal((0x81u, Mods.Alt), HotkeyManager.ReadHotkey(Slot.CaptureArea));
        Assert.Equal((0u, Mods.None), HotkeyManager.ReadHotkey(Slot.HistoryOverlay));
        Assert.Equal((0u, Mods.None), HotkeyManager.ReadHotkey(Slot.CaptureLastArea));
        Assert.Equal((0x81u, Mods.Control), HotkeyManager.ReadHotkey(Slot.QuickCapture));
    }

    [Fact]
    public void AnActionKeepsUpToFourShortcutsInOrder()
    {
        var slot = Slot.CaptureArea;
        Assert.Empty(HotkeyManager.SetHotkey(slot, 3, 'X', Mods.Control | Mods.Win));
        Assert.Equal([('X', DefaultModifiers), ((char)0x2C, Mods.None), ('S', WinShift), ('X', Mods.Control | Mods.Win)],
            HotkeyManager.ReadHotkeys(slot).Select(h => ((char)h.KeyCode, h.Modifiers)));
        // A fifth is ignored, a repeat of one it already has changes nothing.
        HotkeyManager.SetHotkey(slot, 4, 'Q', Mods.Alt);
        HotkeyManager.SetHotkey(slot, 0, 'X', Mods.Control | Mods.Win);
        Assert.Equal(4, HotkeyManager.ReadHotkeys(slot).Count);
        Assert.Equal(('X', DefaultModifiers), ((char)HotkeyManager.ReadHotkey(slot).KeyCode, HotkeyManager.ReadHotkey(slot).Modifiers));
        Assert.False(HotkeyManager.IsDefault(slot));
        Assert.Equal("Ctrl+Shift+X", HotkeyManager.MenuShortcut(slot));

        // Replacing one keeps its place; removing the first promotes the next.
        HotkeyManager.SetHotkey(slot, 1, 'X', Mods.Shift | Mods.Win);
        Assert.Equal("Win+Shift+X", HotkeyManager.DisplayString(HotkeyManager.ReadHotkeys(slot)[1].KeyCode, Mods.Shift | Mods.Win));
        HotkeyManager.RemoveHotkey(slot, 0);
        Assert.Equal([((uint)'X', Mods.Shift | Mods.Win), ((uint)'S', WinShift), ((uint)'X', Mods.Control | Mods.Win)],
            HotkeyManager.ReadHotkeys(slot));
        Assert.Equal("Win+Shift+X", HotkeyManager.MenuShortcut(slot));

        while (HotkeyManager.ReadHotkeys(slot).Count > 0) HotkeyManager.RemoveHotkey(slot, 0);
        Assert.Null(HotkeyManager.MenuShortcut(slot));
        Assert.False(HotkeyManager.IsDefault(slot));

        HotkeyManager.ResetHotkeys(slot);
        Assert.Equal(HotkeyManager.DefaultHotkeys(slot), HotkeyManager.ReadHotkeys(slot));
        Assert.True(HotkeyManager.IsDefault(slot));
        Assert.False(Defaults.Has(slot.AdditionalKey));
    }

    [Fact]
    public void ACombinationMovesBetweenActionsWithoutTouchingTheirOtherShortcuts()
    {
        HotkeyManager.SetHotkey(Slot.ScrollCapture, 0, 'Q', Mods.Alt);
        HotkeyManager.SetHotkey(Slot.ScrollCapture, 1, 'W', Mods.Alt);
        Assert.Equal([Slot.ScrollCapture], HotkeyManager.SetHotkey(Slot.RecordGIF, 0, 'W', Mods.Alt));
        Assert.Equal([((uint)'Q', Mods.Alt)], HotkeyManager.ReadHotkeys(Slot.ScrollCapture));
        Assert.Equal([((uint)'W', Mods.Alt)], HotkeyManager.ReadHotkeys(Slot.RecordGIF));

        // Taking a default chord from another action leaves that action with none.
        Assert.Equal([Slot.QuickCapture], HotkeyManager.SetHotkey(Slot.RecordGIF, 1, 'S', DefaultModifiers));
        Assert.Empty(HotkeyManager.ReadHotkeys(Slot.QuickCapture));
        // Its reset takes the default back.
        Assert.Equal([Slot.RecordGIF], HotkeyManager.ResetHotkeys(Slot.QuickCapture));
        Assert.Equal([((uint)'W', Mods.Alt)], HotkeyManager.ReadHotkeys(Slot.RecordGIF));
        Assert.True(HotkeyManager.IsDefault(Slot.QuickCapture));
    }

    [Fact]
    public void ImportedDuplicatesInExtraShortcutsKeepTheFirstAction()
    {
        HotkeyManager.SetHotkey(Slot.CaptureArea, 1, 'K', Mods.Alt);
        Defaults.SetNode(Slot.ClearHistory.AdditionalKey, JsonNode.Parse("""[{"keyCode":75,"modifiers":1},{"keyCode":76,"modifiers":1},"junk",{"keyCode":0,"modifiers":2}]"""));
        HotkeyManager.SaveHotkey(Slot.ClearHistory, 'J', Mods.Alt);
        Assert.Equal([((uint)'J', Mods.Alt), ((uint)'K', Mods.Alt), ((uint)'L', Mods.Alt)], HotkeyManager.ReadHotkeys(Slot.ClearHistory));
        HotkeyManager.ResolveDuplicateHotkeys();
        Assert.Equal([((uint)'J', Mods.Alt), ((uint)'L', Mods.Alt)], HotkeyManager.ReadHotkeys(Slot.ClearHistory));
        Assert.Equal([((uint)'X', DefaultModifiers), ((uint)'K', Mods.Alt), ((uint)'S', WinShift)], HotkeyManager.ReadHotkeys(Slot.CaptureArea));
    }

    [Fact]
    public void PrintScreenAndFunctionKeysWorkWithoutAModifier()
    {
        Assert.True(HotkeyManager.IsBindable(0x2C, Mods.None));
        Assert.True(HotkeyManager.IsBindable(0x2C, Mods.Control));
        Assert.True(HotkeyManager.IsBindable(0x71, Mods.None));
        Assert.False(HotkeyManager.IsBindable('X', Mods.None));
        Assert.False(HotkeyManager.IsBindable(0x11, Mods.Control));
        Assert.Equal("PrtScn", HotkeyManager.KeyString(0x2C));
        Assert.Equal("Ctrl+PrtScn", HotkeyManager.DisplayString(0x2C, Mods.Control));
        Assert.Equal(Mods.Win, LowLevelHotkeys.ModifierFlag(0x5C));
        Assert.Equal(Mods.Control, LowLevelHotkeys.ModifierFlag(0xA3));
        Assert.Equal(Mods.None, LowLevelHotkeys.ModifierFlag(0x2C));
        Assert.True(LowLevelHotkeys.Matches(0x2C, Mods.None, 0x2C, false, false, false, false));
        Assert.False(LowLevelHotkeys.Matches(0x2C, Mods.None, 0x2C, false, true, false, false));
    }

    [Fact]
    public void EveryShortcutOfAnActionIsRegistered()
    {
        var armed = new Dictionary<int, (uint KeyCode, Mods Modifiers)>();
        int id = 0;
        var manager = new HotkeyManager((key, mods, _) =>
        {
            armed.Add(++id, (key, mods));
            return id;
        }, registration => armed.Remove(registration));
        HotkeyManager.SetHotkey(Slot.CaptureArea, 1, 0x2C, Mods.None);
        HotkeyManager.SetHotkey(Slot.CaptureArea, 2, 'X', Mods.Shift | Mods.Win);
        manager.Register(Slot.CaptureArea, () => { });
        Assert.Equal([((uint)'X', DefaultModifiers), (0x2Cu, Mods.None), ((uint)'X', Mods.Shift | Mods.Win)], armed.Values);
        HotkeyManager.RemoveHotkey(Slot.CaptureArea, 1);
        manager.ReloadBindings();
        Assert.Equal(2, armed.Count);
        manager.UnregisterAll();
        Assert.Empty(armed);
    }

    [Fact]
    public void ModifierDisplayAndSpecialKeysHaveStableNames()
    {
        Assert.Equal("Ctrl+Win+Alt+Shift", HotkeyManager.ModifierString(Mods.Control | Mods.Win | Mods.Alt | Mods.Shift));
        Assert.Equal("", HotkeyManager.ModifierString(Mods.None));
        Assert.True(HotkeyManager.IsFunctionKey(0x70));
        Assert.True(HotkeyManager.IsFunctionKey(0x83));
        Assert.False(HotkeyManager.IsFunctionKey('A'));
        Assert.Equal("Space", HotkeyManager.KeyString(0x20));
        Assert.Equal("F5", HotkeyManager.KeyString(0x74));
    }

    [Fact]
    public void SuspensionDisarmsSlotsAndUsesTheLatestCallbacksAndBindingsOnResume()
    {
        var armed = new Dictionary<int, (uint KeyCode, Mods Modifiers, Action Callback)>();
        int id = 0;
        var manager = new HotkeyManager((key, mods, callback) =>
        {
            armed.Add(++id, (key, mods, callback));
            return id;
        }, registration => armed.Remove(registration));
        const Mods modifiers = Mods.Control | Mods.Alt;
        var slot = Slot.CaptureLastArea;
        HotkeyManager.SaveHotkey(slot, 0x82, modifiers);
        manager.Register(slot, () => throw new InvalidOperationException("Superseded callback"));
        Assert.Equal(0x82u, Assert.Single(armed.Values).KeyCode);
        manager.Suspend();
        Assert.Empty(armed);
        HotkeyManager.SaveHotkey(slot, 0x83, modifiers);
        bool called = false;
        manager.Register(slot, () => called = true);
        Assert.Empty(armed);
        manager.Resume();
        var binding = Assert.Single(armed.Values);
        Assert.Equal((0x83u, modifiers), (binding.KeyCode, binding.Modifiers));
        binding.Callback();
        Assert.True(called);
        manager.UnregisterAll();
        Assert.Empty(armed);
    }

    [Fact]
    public void SuspendReleasesNativeHotkeysAndResumesTheLatestBinding()
    {
        KeyboardShortcutMatcherTests.RunSta(() =>
        {
            MessageWindow.Create();
            var manager = HotkeyManager.Shared;
            var slot = Slot.CaptureLastArea;
            uint first = 0x82;
            uint second = 0x83;
            const Mods mods = Mods.Control | Mods.Shift | Mods.Alt;
            // Probe with a different hwnd to verify actual system-wide ownership.
            using var source = new HwndSource(new HwndSourceParameters("ShortcutProbe"));
            bool IsFree(uint key)
            {
                bool available = RegisterHotKey(source.Handle, 1, (uint)mods, key);
                if (available) UnregisterHotKey(source.Handle, 1);
                return available;
            }
            const int requiresInteractiveWindowStation = 1459;
            bool canRegister = IsFree(first);
            int registrationError = Marshal.GetLastWin32Error();
            // Headless Windows sessions cannot own a system-wide hotkey.
            // The registration lifecycle is also covered without user32.
            if (!canRegister && registrationError == requiresInteractiveWindowStation) return;
            Assert.True(canRegister, $"RegisterHotKey probe failed with Win32 error {registrationError}.");
            Assert.True(IsFree(second), $"RegisterHotKey probe failed with Win32 error {Marshal.GetLastWin32Error()}.");
            try
            {
                HotkeyManager.SaveHotkey(slot, first, mods);
                manager.Register(slot, () => { });
                Assert.False(IsFree(first));
                manager.Suspend();
                Assert.True(IsFree(first));
                HotkeyManager.SaveHotkey(slot, second, mods);
                manager.Register(slot, () => { });
                Assert.True(IsFree(second));
                manager.Resume();
                Assert.True(IsFree(first));
                Assert.False(IsFree(second));
            }
            finally
            {
                manager.UnregisterAll();
                manager.Resume();
            }
            Assert.True(IsFree(second));
        });
    }

    [DllImport("user32.dll", SetLastError = true)]
    private static extern bool RegisterHotKey(IntPtr hwnd, int id, uint modifiers, uint key);

    [DllImport("user32.dll")]
    private static extern bool UnregisterHotKey(IntPtr hwnd, int id);
}
