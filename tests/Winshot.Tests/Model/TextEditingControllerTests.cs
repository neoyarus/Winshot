using System.Windows.Controls;
using System.Windows.Documents;
using System.Windows.Interop;

namespace Winshot.Tests;

public sealed class TextEditingControllerTests
{
    [Fact]
    public void ScaledEditingCommitsRichTextWithASeparateUndoHistory() => ModelTestApartment.Run(() =>
    {
        var parent = new Canvas { Focusable = true };
        using var host = new HwndSource(new HwndSourceParameters("Model text editing test") { Width = 640, Height = 480 });
        host.RootVisual = parent;
        var canvas = new TestCanvas();
        var controller = new TextEditingController { FontSize = 20 };
        controller.Show(parent, new Point(40, 70), Colors.Blue, canvas);

        var view = Assert.IsAssignableFrom<ScopedUndoTextView>(controller.TextView);
        Assert.Equal(99, Canvas.GetLeft(view));
        Assert.Equal(145, Canvas.GetTop(view));
        parent.Measure(new Size(640, 480));
        parent.Arrange(new Rect(0, 0, 640, 480));
        parent.UpdateLayout();
        var paragraph = Assert.IsType<Paragraph>(view.Document.Blocks.FirstBlock);
        paragraph.Inlines.Add(new Run("First"));
        paragraph.Inlines.Add(new LineBreak());
        paragraph.Inlines.Add(new Run("Second"));
        view.SelectAll();
        controller.ToggleBold();
        controller.ToggleUnderline();
        controller.ApplyColorToLiveText(Colors.Purple);
        Assert.True(view.CanUndo);
        Assert.Empty(canvas.UndoStack);

        controller.Commit(canvas);
        var annotation = Assert.Single(canvas.Annotations);
        Assert.Equal(new Point(40, 70), annotation.TextDrawRect.TopLeft);
        Assert.Equal("First\nSecond", annotation.Text);
        Assert.All(annotation.AttributedText!.Runs.Where(run => run.Text != "\n"), run =>
        {
            Assert.True(run.Bold);
            Assert.True(run.Underline);
            Assert.Equal(Colors.Purple, run.Foreground);
        });
        Assert.NotNull(annotation.TextImage);
        Assert.Single(canvas.UndoStack);
        Assert.Empty(parent.Children);
        Assert.False(view.CanUndo);

        controller.Edit(parent, annotation, canvas);
        Assert.Empty(canvas.Annotations);
        controller.Cancel(canvas);
        Assert.Same(annotation, Assert.Single(canvas.Annotations));
        Assert.Single(canvas.UndoStack);
    });

    private sealed class TestCanvas : TextEditingCanvas
    {
        public List<Annotation> Annotations { get; set; } = [];
        public List<UndoEntry> UndoStack { get; set; } = [];
        public List<UndoEntry> RedoStack { get; set; } = [];
        public double CurrentStrokeWidth => 3;
        public Color CurrentColor => Colors.Blue;
        public Point CanvasToView(Point point) => new(point.X * 2 + 19, point.Y * 2 + 5);
        public Point ViewToCanvas(Point point) => new((point.X - 19) / 2, (point.Y - 5) / 2);
        public Color OpacityAppliedColor(AnnotationTool tool) => CurrentColor;
    }
}
