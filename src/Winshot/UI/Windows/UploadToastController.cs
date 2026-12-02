using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Media.Animation;

namespace Winshot;

public class UploadToastController
{
    private const double ToastWidth = 380;
    private Window? window;
    private ScreenInfo? screen;
    private ToastView? toast;
    private DispatcherTimer? dismissTask;
    private CancellationTokenSource? animation;
    private bool animatingOut;
    public Action? OnDismiss { get; set; }

    public void Show(string status)
    {
        if (EditorWindowChrome.PreferredScreen() is not { } display) return;
        if (window != null)
        {
            dismissTask?.Stop();
            animation?.Cancel();
            window.Close();
        }
        animatingOut = false;
        screen = display;
        toast = new ToastView(status, AnimateOut);
        window = EditorWindowChrome.Panel(toast, exclude: false);
        window.SetPixelBounds(EditorWindowChrome.PixelFrame(Frame(56, hidden: true)));
        window.OrderFrontRegardless();
        Animate(Frame(56), .3, -3, 1);
    }

    public void UpdateProgress(double fraction)
    {
        if (toast != null && double.IsFinite(fraction))
            toast.Status.Text = LF("Uploading... %d%%", (int)(fraction * 100));
    }

    public void ShowSuccess(string link, string deleteURL)
    {
        if (toast == null || window == null) return;
        var height = toast.SetSuccess(link, () =>
        {
            if (Uri.TryCreate(link, UriKind.Absolute, out var url) && url.Scheme is "http" or "https")
            {
                Shell.Open(url.AbsoluteUri);
                Dismiss();
            }
        });
        Animate(Frame(height), .15, -2, 1);
        ScheduleDismiss(8);
    }

    public void ShowError(string message, bool asUploadFailure = true)
    {
        if (toast == null || window == null) return;
        string full = asUploadFailure ? LF("Upload failed: %@", message) : message;
        var height = toast.SetError(full);
        Animate(Frame(height), .15, -2, 1);
        ScheduleDismiss(6);
    }

    private Rect Frame(double height, bool hidden = false)
    {
        var display = screen!;
        var full = display.PixelBounds;
        var work = display.PixelWorkArea;
        double width = ToastWidth * display.Scale;
        double y = hidden ? work.Y - (height + 10) * display.Scale : work.Y + 12 * display.Scale;
        return new Rect(full.X + (full.Width - width) / 2, y, width, height * display.Scale);
    }

    private void ScheduleDismiss(double seconds)
    {
        dismissTask?.Stop();
        dismissTask = MainThread.AsyncAfter(seconds, AnimateOut);
    }

    private void Animate(Rect destination, double duration, double curve, double opacity, Action? completed = null)
    {
        if (window == null) return;
        animation?.Cancel();
        animation?.Dispose();
        animation = new CancellationTokenSource();
        EditorWindowChrome.AnimateWindow(window, destination, duration, curve, opacity, animation.Token, completed);
    }

    private void AnimateOut()
    {
        if (window == null || animatingOut) return;
        animatingOut = true;
        Animate(Frame(window.ActualHeight, hidden: true), .35, 3, 0, Dismiss);
    }

    public void Dismiss()
    {
        dismissTask?.Stop();
        dismissTask = null;
        animation?.Cancel();
        animation?.Dispose();
        animation = null;
        window?.Close();
        window = null;
        toast = null;
        var callback = OnDismiss;
        OnDismiss = null;
        callback?.Invoke();
    }

    internal static FrameworkElement RenderView(string status, string? link = null, string? error = null)
    {
        var sample = new ToastView(status, () => { });
        sample.Width = ToastWidth;
        sample.Height = link != null ? sample.SetSuccess(link, () => { }) : error != null ? sample.SetError(error) : 56;
        return sample;
    }

    private sealed class ToastView : Grid
    {
        private readonly System.Windows.Controls.Image icon;
        private readonly Spinner spinner;
        private readonly bool dark = SystemAppearance.IsDarkMode;
        private readonly Canvas content = new();
        public TextBlock Status { get; }
        private Color LabelColor => dark ? Colors.White : ColorExtensions.White(.12, 1);

        public ToastView(string status, Action dismiss)
        {
            var background = dark ? ColorExtensions.White(.18, .92) : ColorExtensions.White(.98, .95);
            Children.Add(new Border
            {
                CornerRadius = new CornerRadius(14), Background = background.ToBrush(),
                BorderBrush = (dark ? Colors.White : Colors.Black).WithAlpha(.15).ToBrush(), BorderThickness = new Thickness(.5)
            });
            Children.Add(content);
            Status = EditorWindowChrome.Label(status, 13, LabelColor, 500);
            Status.TextWrapping = TextWrapping.Wrap;
            icon = new System.Windows.Controls.Image
            {
                Width = 28, Height = 28, Source = BitmapUtil.AppResource("AppIcon256.png"),
                Visibility = Visibility.Collapsed
            };
            spinner = new Spinner(LabelColor) { Width = 20, Height = 20 };
            AutomationProperties.SetName(spinner, status);
            Place(icon, 14, 14);
            Place(spinner, 14, 18);
            Status.Width = ToastWidth - 66;
            Place(Status, 50, 19);

            MouseLeftButtonDown += (_, _) => dismiss();
        }

        public double SetSuccess(string link, Action open)
        {
            var label = EditorWindowChrome.Label(link, 11, LabelColor.WithAlpha(.63));
            label.TextWrapping = TextWrapping.Wrap;
            label.Width = ToastWidth - 140;
            label.Measure(new Size(label.Width, 200));
            var linkHeight = Math.Max(16, Math.Ceiling(label.DesiredSize.Height));
            double height = Math.Max(64, linkHeight + 42);
            ResetIcon(height);

            Status.Text = L("URL copied to the clipboard");
            Status.FontWeight = FontWeights.SemiBold;
            Status.Width = ToastWidth - 140;
            Status.TextWrapping = TextWrapping.NoWrap;
            Status.TextTrimming = TextTrimming.CharacterEllipsis;
            Status.Foreground = LabelColor.ToBrush();
            Canvas.SetTop(Status, 10);

            Place(label, 50, height - 10 - linkHeight);
            var button = EditorWindowChrome.Button(
                EditorWindowChrome.Label(L("Open"), 12, LabelColor, 500), open, 62, 28, 6,
                (dark ? Colors.White.WithAlpha(.12) : Colors.White).ToBrush(),
                (dark ? Colors.White.WithAlpha(.2) : ColorExtensions.White(.93, 1)).ToBrush(),
                (dark ? Colors.White : Colors.Black).WithAlpha(.13).ToBrush());
            Place(button, ToastWidth - 76, (height - 28) / 2);
            return height;
        }

        public double SetError(string message)
        {
            Status.Text = message;
            Status.Foreground = MacColors.SystemRed.ToBrush();
            Status.FontWeight = FontWeights.Medium;
            Status.Width = ToastWidth - 66;
            Status.TextWrapping = TextWrapping.Wrap;
            Status.TextTrimming = TextTrimming.None;
            Status.Measure(new Size(Status.Width, 200));
            double height = Math.Max(56, Math.Ceiling(Status.DesiredSize.Height) + 28);
            ResetIcon(height);
            Canvas.SetTop(Status, (height - Status.DesiredSize.Height) / 2);
            return height;
        }

        private void ResetIcon(double height)
        {
            content.Children.Clear();
            icon.Visibility = Visibility.Visible;
            Place(icon, 14, (height - 28) / 2);
            Place(Status, 50, 0);
        }

        private void Place(FrameworkElement child, double x, double y)
        {
            Canvas.SetLeft(child, x);
            Canvas.SetTop(child, y);
            content.Children.Add(child);
        }
    }

    private sealed class Spinner : FrameworkElement
    {
        private readonly Color tint;
        public Spinner(Color tint)
        {
            this.tint = tint;
            var rotate = new RotateTransform();
            RenderTransform = rotate;
            RenderTransformOrigin = new Point(.5, .5);
            Loaded += (_, _) => rotate.BeginAnimation(RotateTransform.AngleProperty,
                new DoubleAnimation(0, 360, TimeSpan.FromSeconds(.8)) { RepeatBehavior = RepeatBehavior.Forever });
            Unloaded += (_, _) => rotate.BeginAnimation(RotateTransform.AngleProperty, null);
        }

        protected override void OnRender(DrawingContext context)
        {
            for (int i = 0; i < 12; i++)
            {
                double angle = i * Math.PI / 6;
                var delta = new Vector(Math.Sin(angle), Math.Cos(angle));
                var middle = new Point(ActualWidth / 2, ActualHeight / 2);
                var pen = new Pen(tint.WithAlpha((i + 2) / 13.0).ToBrush(), 1.6)
                {
                    StartLineCap = PenLineCap.Round,
                    EndLineCap = PenLineCap.Round
                };
                context.DrawLine(pen, middle + delta * 5, middle + delta * 9);
            }
        }
    }
}
