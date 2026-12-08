using System.Runtime.ExceptionServices;
using System.Windows.Input;

namespace Winshot.Tests;

[Collection("Overlay")]
public class OverlayAutoSelectionTests
{
    [Theory]
    [InlineData("drag")]
    [InlineData("anchor")]
    [InlineData("full screen")]
    [InlineData("restore")]
    public void SelectingRunsOcrOnce(string gesture) => OverlayTestScope.Run(() =>
    {
        var (view, capture) = OverlayTestScope.Create();
        view.AutoOCRMode = true;
        Select(view, gesture);
        Assert.Equal(OverlayView.SelectionState.Selected, view.State);
        Assert.Equal(1, capture.OcrRequests);
        Assert.False(view.AutoOCRMode);
        Assert.False(view.ShowToolbars);

        view.ApplySelection(new Rect(30, 40, 120, 80));
        Assert.Equal(1, capture.OcrRequests);
        Assert.True(view.ShowToolbars);
    });

    [Theory]
    [InlineData("quick", "anchor")]
    [InlineData("quick", "full screen")]
    [InlineData("scroll", "anchor")]
    [InlineData("add", "anchor")]
    [InlineData("record", "anchor")]
    public void SelectionRoutesEachOneShotAction(string action, string gesture) => OverlayTestScope.Run(() =>
    {
        var (view, capture) = OverlayTestScope.Create();
        view.AutoQuickSaveMode = action == "quick";
        view.AutoScrollCaptureMode = action == "scroll";
        view.AutoConfirmMode = action == "add";
        view.AutoEnterRecordingMode = action == "record";

        Select(view, gesture);
        Assert.Equal(action == "quick" ? 1 : 0, capture.QuickRequests);
        Assert.Equal(action == "add" ? 1 : 0, capture.Confirms);
        Assert.Equal(action == "record" ? 1 : 0, capture.RecordingRequests);
        if (action == "scroll")
            Assert.Equal(view.SelectionRect, Assert.Single(capture.ScrollRequests));
        else
            Assert.Empty(capture.ScrollRequests);
        Assert.False(view.AutoQuickSaveMode || view.AutoScrollCaptureMode || view.AutoConfirmMode || view.AutoEnterRecordingMode);
    });

    [Fact]
    public void PlainSelectionHasNoAutoAction() => OverlayTestScope.Run(() =>
    {
        var (view, capture) = OverlayTestScope.Create();
        Select(view, "anchor");
        Assert.True(view.ShowToolbars);
        view.ApplySelection(new Rect(30, 40, 120, 80));
        Assert.True(view.ShowToolbars);
        Assert.Equal(0, capture.OcrRequests + capture.QuickRequests + capture.Confirms + capture.RecordingRequests);
        Assert.Empty(capture.ScrollRequests);
    });

    [Fact]
    public void EscapeCancelsAnAnchoredSelectionWithoutDismissing() => OverlayTestScope.Run(() =>
    {
        var (view, capture) = OverlayTestScope.Create();
        view.RightMouseDown(new Point(20, 20));
        view.UpdateSelection(new Point(200, 150));

        Assert.Equal(OverlayView.SelectionState.Selecting, view.State);
        Assert.True(view.HandleKeyDown(Key.Escape));
        Assert.Equal(OverlayView.SelectionState.Idle, view.State);
        Assert.Equal(default, view.SelectionRect);
        Assert.Equal(0, capture.CancelRequests);
    });

    [Fact]
    public void RightClickWithoutDragKeepsTheColorWheelOpenForAClick() => OverlayTestScope.Run(() =>
    {
        var (view, _) = OverlayTestScope.Create();
        view.ApplySelection(new Rect(30, 40, 300, 220));
        var center = new Point(150, 120);
        var swatch = new Point(222, 120);
        var wheel = view.ColorWheel;
        var original = view.CurrentColor;

        view.RightMouseDown(center);
        view.RightMouseUp(center);
        Assert.True(wheel.IsVisible);
        Assert.True(wheel.IsSticky);
        Assert.Equal(original, view.CurrentColor);

        view.ApplyColorWheelChoice(swatch);
        Assert.False(wheel.IsVisible);
        Assert.Equal(wheel.Colors[4], view.CurrentColor);

        view.RightMouseDown(center);
        view.RightMouseUp(center + new Vector(0, 72));
        Assert.False(wheel.IsVisible);
        Assert.Equal(wheel.Colors[0], view.CurrentColor);
    });

    [Fact]
    public void OcrHidesToolbarsAndBlocksConfirmUntilCancelledOrReset() => OverlayTestScope.Run(() =>
    {
        var (view, capture) = OverlayTestScope.Create();
        view.ApplySelection(new Rect(30, 40, 120, 80));
        view.IsRecognizingText = true;
        Assert.False(view.ShowToolbars);
        Assert.True(view.HandleKeyDown(Key.Enter));
        Assert.True(view.HandleKeyDown(Key.C, ModifierKeys.Control));
        Assert.Equal(0, capture.Confirms + capture.QuickRequests);
        Assert.True(view.HandleKeyDown(Key.Escape));
        Assert.Equal(1, capture.CancelRequests);
        view.Reset();
        Assert.False(view.IsRecognizingText);
    });

    [Fact]
    public void ClickUsesWindowSnapOrFullScreenFallback() => OverlayTestScope.Run(() =>
    {
        var (view, capture) = OverlayTestScope.Create();
        var target = new Rect(12, 15, 160, 110);
        view.SnapModeSetting = OverlayView.SnapMode.Window;
        view.HoveredSnapRect = target;
        view.HoveredSnapWindowID = (IntPtr)42;
        view.BeginSelection(new Point(33, 48));
        view.FinishSelection();
        Assert.Equal(target, view.SelectionRect);
        Assert.True(view.SelectionIsWindowSnap);
        Assert.Equal((IntPtr)42, view.SnappedWindowID);

        view.ClearSelection();
        view.SnapModeSetting = OverlayView.SnapMode.Off;
        view.BeginSelection(new Point(33, 48));
        view.FinishSelection();
        Assert.Equal(view.Bounds, view.SelectionRect);
        Assert.False(view.SelectionIsWindowSnap);
        Assert.Equal(2, capture.Finished.Count);
    });

    private static void Select(OverlayView view, string gesture)
    {
        var start = new Point(20, 20);
        var end = new Point(200, 150);
        switch (gesture)
        {
            case "drag":
                view.BeginSelection(start);
                view.UpdateSelection(end);
                view.FinishSelection();
                Assert.Equal(new Rect(start, end), view.SelectionRect);
                break;
            case "anchor":
                view.RightMouseDown(start);
                view.RightMouseDown(end);
                Assert.Equal(new Rect(start, end), view.SelectionRect);
                break;
            case "full screen":
                Assert.True(view.HandleKeyDown(Key.F));
                Assert.Equal(view.Bounds, view.SelectionRect);
                break;
            case "restore":
                view.ApplySelection(new Rect(30, 40, 120, 80));
                break;
            default:
                throw new ArgumentOutOfRangeException(nameof(gesture));
        }
    }
}

[CollectionDefinition("Overlay", DisableParallelization = true)]
public class OverlayCollection;

internal static class OverlayTestScope
{
    internal static (OverlayView View, CaptureDelegate Capture) Create(double scale = 1)
    {
        var size = new Size(400, 300);
        var capture = new CaptureDelegate();
        var view = new OverlayView { OverlayDelegate = capture };
        view.Measure(size);
        view.Arrange(new Rect(size));
        view.ScreenshotImage = Quadrants(size, scale);
        return (view, capture);
    }

    internal static BitmapSource Quadrants(Size size, double scale) => BitmapUtil.Render(size, scale, dc =>
    {
        double halfWidth = size.Width / 2, halfHeight = size.Height / 2;
        dc.DrawRectangle(Brushes.Red, null, new Rect(0, 0, halfWidth, halfHeight));
        dc.DrawRectangle(Brushes.Lime, null, new Rect(halfWidth, 0, halfWidth, halfHeight));
        dc.DrawRectangle(Brushes.Blue, null, new Rect(0, halfHeight, halfWidth, halfHeight));
        dc.DrawRectangle(Brushes.Yellow, null, new Rect(halfWidth, halfHeight, halfWidth, halfHeight));
    });

    internal static void Run(Action action)
    {
        ExceptionDispatchInfo? failure = null;
        var thread = new Thread(() =>
        {
            var oldStore = Defaults.FilePath;
            string store = Path.Combine(Path.GetTempPath(), $"winshot-overlay-test-{Guid.NewGuid():N}.json");
            Defaults.UseStore(store);
            try
            {
                Defaults.Set("boundarySnapEnabled", false);
                Defaults.Set("hideCaptureInstructions", true);
                action();
            }
            catch (Exception ex)
            {
                failure = ExceptionDispatchInfo.Capture(ex);
            }
            finally
            {
                Defaults.Flush();
                Defaults.UseStore(oldStore);
                File.Delete(store);
            }
        });
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        thread.Join();
        failure?.Throw();
    }

    internal sealed class CaptureDelegate : OverlayViewDelegate
    {
        public int OcrRequests { get; private set; }
        public int QuickRequests { get; private set; }
        public int Confirms { get; private set; }
        public int RecordingRequests { get; private set; }
        public int CancelRequests { get; private set; }
        public List<Rect> ScrollRequests { get; } = [];
        public List<Rect> Finished { get; } = [];

        public void OverlayViewDidFinishSelection(Rect rect) => Finished.Add(rect);
        public void OverlayViewDidRequestOCR() => OcrRequests++;
        public void OverlayViewDidRequestQuickSave() => QuickRequests++;
        public void OverlayViewDidConfirm() => Confirms++;
        public void OverlayViewDidRequestEnterRecordingMode() => RecordingRequests++;
        public void OverlayViewDidCancel() => CancelRequests++;
        public void OverlayViewDidRequestScrollCapture(Rect rect) => ScrollRequests.Add(rect);
    }
}
