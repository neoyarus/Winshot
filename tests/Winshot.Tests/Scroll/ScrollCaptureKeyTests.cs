using System.Windows.Input;
using KeyAction = Winshot.ScrollCaptureController.ScrollCaptureKeyAction;

namespace Winshot.Tests;

public sealed class ScrollCaptureKeyTests
{
    private static ScrollCaptureController Session() => new(new Rect(0, 0, 100, 100), ScreenInfo.Primary);

    private static KeyAction? ActionFor(Key key, char character, ModifierKeys modifiers = ModifierKeys.None) =>
        ScrollCaptureController.ScrollCaptureKeyActionFor(key, modifiers, character);

    [Fact]
    public void EscapeCancels() => Assert.Equal(KeyAction.Cancel, ActionFor(Key.Escape, '\u001b'));

    [Fact]
    public void ReturnAndEnterStopLikeTheStopButton()
    {
        // WPF maps the main and numeric keypad Enter keys to VK_RETURN.
        Assert.Equal(KeyAction.Stop, ActionFor(Key.Return, '\r'));
        Assert.Equal(KeyAction.Stop, ActionFor(Key.Enter, '\u0003'));
    }

    [Fact]
    public void ControlCStopsAndCopies() => Assert.Equal(KeyAction.StopAndCopy, ActionFor(Key.C, 'c', ModifierKeys.Control));

    [Fact]
    public void ControlCFollowsTheLayoutCharacter()
    {
        Assert.Null(ActionFor(Key.C, 'j', ModifierKeys.Control));
        Assert.Equal(KeyAction.StopAndCopy, ActionFor(Key.I, 'c', ModifierKeys.Control));
    }

    [Fact]
    public void OtherKeysPassThrough()
    {
        Assert.Null(ActionFor(Key.C, 'c'));
        Assert.Null(ActionFor(Key.C, 'c', ModifierKeys.Control | ModifierKeys.Shift));
        Assert.Null(ActionFor(Key.V, 'v', ModifierKeys.Control));
        Assert.Null(ActionFor(Key.Return, '\r', ModifierKeys.Control));
        Assert.Null(ActionFor(Key.A, 'a'));
    }

    [Fact]
    public void ASessionReportsItsResultOnce()
    {
        var controller = Session();
        int reports = 0;
        controller.OnSessionDone = _ => reports++;
        controller.StopSession();
        controller.StopSession();
        controller.StopSession();
        Assert.Equal(1, reports);
    }

    [Fact]
    public void StopDeliversAsTheCaptureModeSays()
    {
        var controller = Session();
        controller.StopSession();
        foreach (var mode in Enum.GetValues<QuickCaptureMode>())
        {
            var (copy, save, path) = controller.GetDelivery(mode);
            Assert.Equal(mode is QuickCaptureMode.CopyImage or QuickCaptureMode.SaveAndCopyImage, copy);
            Assert.Equal(mode is QuickCaptureMode.SaveToFile or QuickCaptureMode.SaveAndCopyImage or QuickCaptureMode.SaveAndCopyPath, save);
            Assert.Equal(mode == QuickCaptureMode.SaveAndCopyPath ? true : (bool?)null, path);
        }
    }

    [Fact]
    public void ControlCAlwaysCopiesTheImage()
    {
        var controller = Session();
        controller.CopySession();
        foreach (var mode in Enum.GetValues<QuickCaptureMode>())
        {
            var (copy, save, path) = controller.GetDelivery(mode);
            Assert.True(copy);
            Assert.Equal(mode is QuickCaptureMode.SaveToFile or QuickCaptureMode.SaveAndCopyImage or QuickCaptureMode.SaveAndCopyPath, save);
            Assert.NotEqual(true, path);
        }
    }
}
