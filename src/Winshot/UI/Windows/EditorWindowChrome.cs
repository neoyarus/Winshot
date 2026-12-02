using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media.Effects;

namespace Winshot;

internal static class EditorWindowChrome
{
    public static ScreenInfo? PreferredScreen(Point? globalPixel = null)
    {
        var point = globalPixel ?? ScreenInfo.CursorGlobalPixel;
        var displays = ScreenInfo.All;
        return displays.FirstOrDefault(item => item.ContainsGlobalPixel(point)) ?? displays.FirstOrDefault();
    }

    public static Window Panel(FrameworkElement content, bool activate = false, bool exclude = true)
    {
        var window = new Window
        {
            Content = content, WindowStyle = WindowStyle.None, ResizeMode = ResizeMode.NoResize,
            AllowsTransparency = true, Background = Brushes.Transparent, Topmost = true,
            ShowInTaskbar = false, ShowActivated = activate, UseLayoutRounding = true
        };
        window.SourceInitialized += (_, _) =>
        {
            window.MakeToolWindow();
            if (!activate) window.MakeNonActivating();
            if (exclude) window.ExcludeFromCapture();
            if (HwndSource.FromHwnd(window.Handle) is { } source)
                source.AddHook(MenuHook);
        };
        return window;
    }

    private static nint MenuHook(nint hwnd, int msg, nint wParam, nint lParam, ref bool handled)
    {
        var result = NativeMenu.HandleInitMenuPopup(hwnd, msg, wParam, lParam);
        handled = result.HasValue;
        return result.GetValueOrDefault();
    }

    public static Int32Rect PixelFrame(Rect frame) => new(
        (int)Math.Round(frame.X), (int)Math.Round(frame.Y),
        Math.Max(1, (int)Math.Round(frame.Width)), Math.Max(1, (int)Math.Round(frame.Height)));

    public static Rect PixelRect(Int32Rect frame) => new(frame.X, frame.Y, frame.Width, frame.Height);

    public static Rect Fit(Size content, Rect bounds, bool fill = false)
    {
        if (bounds.IsEmpty || content.Width <= 0 || content.Height <= 0) return Rect.Empty;
        double x = bounds.Width / content.Width, y = bounds.Height / content.Height;
        double scale = fill ? Math.Max(x, y) : Math.Min(x, y);
        double width = content.Width * scale, height = content.Height * scale;
        return new Rect(bounds.X + (bounds.Width - width) / 2, bounds.Y + (bounds.Height - height) / 2, width, height);
    }

    public static Rect Center(Size size, Rect bounds) =>
        new(bounds.X + (bounds.Width - size.Width) / 2, bounds.Y + (bounds.Height - size.Height) / 2, size.Width, size.Height);

    public static TextBlock Label(string title, double size, Color color, int weight = 400, bool mono = false) => new()
    {
        Text = title, FontFamily = mono ? UIFonts.Monospaced : UIFonts.System, FontSize = size,
        FontWeight = FontWeight.FromOpenTypeWeight(weight), Foreground = color.ToBrush(),
        VerticalAlignment = VerticalAlignment.Center
    };

    public static SymbolIcon Icon(string symbol, double size, Color color) => new()
    {
        Symbol = symbol, Width = size, Height = size, SymbolSize = size, Foreground = color.ToBrush()
    };

    public static Button Button(object content, Action action, double width = double.NaN, double height = double.NaN,
        double radius = 0, Brush? background = null, Brush? hover = null, Brush? border = null)
    {
        var root = new FrameworkElementFactory(typeof(Border));
        root.Name = "ButtonSurface";
        root.SetValue(Border.CornerRadiusProperty, new CornerRadius(radius));
        root.SetValue(Border.BackgroundProperty, new TemplateBindingExtension(Control.BackgroundProperty));
        root.SetValue(Border.BorderBrushProperty, new TemplateBindingExtension(Control.BorderBrushProperty));
        root.SetValue(Border.BorderThicknessProperty, new TemplateBindingExtension(Control.BorderThicknessProperty));
        root.SetValue(Border.PaddingProperty, new TemplateBindingExtension(Control.PaddingProperty));
        var presenter = new FrameworkElementFactory(typeof(ContentPresenter));
        presenter.SetValue(FrameworkElement.HorizontalAlignmentProperty, HorizontalAlignment.Center);
        presenter.SetValue(FrameworkElement.VerticalAlignmentProperty, VerticalAlignment.Center);
        root.AppendChild(presenter);
        var template = new ControlTemplate(typeof(Button)) { VisualTree = root };
        AddState(UIElement.IsMouseOverProperty, hover ?? Colors.White.WithAlpha(.10).ToBrush());
        AddState(System.Windows.Controls.Primitives.ButtonBase.IsPressedProperty, hover ?? Colors.White.WithAlpha(.16).ToBrush());
        var button = new Button
        {
            Content = content, Template = template, Width = width, Height = height, Background = background ?? Brushes.Transparent,
            BorderBrush = border, BorderThickness = border == null ? new Thickness(0) : new Thickness(1)
        };
        button.Click += (_, _) => action();
        return button;

        void AddState(DependencyProperty property, Brush tint)
        {
            var trigger = new Trigger { Property = property, Value = true };
            trigger.Setters.Add(new Setter(Border.BackgroundProperty, tint, "ButtonSurface"));
            template.Triggers.Add(trigger);
        }
    }

    public static DragDropEffects DragFile(DependencyObject source, string file, BitmapSource? preview = null)
    {
        try
        {
            var data = new DataObject(DataFormats.FileDrop, new[] { file });
            if (preview != null) EditorNative.SetDragImage(data, preview);
            return DragDrop.DoDragDrop(source, data, DragDropEffects.Copy);
        }
        catch (Exception ex) when (ex is ExternalException or InvalidOperationException)
        {
            Log.Error("Image drag failed", ex);
            return DragDropEffects.None;
        }
    }

    public static void DrawCentered(DrawingContext context, string title, Rect bounds, double size, Color color, int weight = 400, bool mono = false)
    {
        var text = UIFonts.Text(title, size, color, weight, mono);
        context.DrawText(text, new Point(bounds.X + (bounds.Width - text.Width) / 2, bounds.Y + (bounds.Height - text.Height) / 2));
    }

    public static async void AnimateWindow(Window window, Rect target, double duration, double power, double opacity, CancellationToken token,
        Action? completion = null)
    {
        Rect start = PixelRect(window.PixelBounds);
        double alpha = window.Opacity;
        var elapsed = Stopwatch.StartNew();
        while (!token.IsCancellationRequested && window.IsVisible)
        {
            double t = Math.Clamp(elapsed.Elapsed.TotalSeconds / duration, 0, 1);
            double progress = power < 0 ? 1 - Math.Pow(1 - t, -power) :
                power == 0 ? t * t * (3 - 2 * t) : Math.Pow(t, power);
            window.SetPixelBounds(PixelFrame(new Rect(
                start.X + (target.X - start.X) * progress, start.Y + (target.Y - start.Y) * progress,
                start.Width + (target.Width - start.Width) * progress, start.Height + (target.Height - start.Height) * progress)));
            window.Opacity = alpha + (opacity - alpha) * progress;
            if (t >= 1)
            {
                completion?.Invoke();
                return;
            }
            try { await Task.Delay(16, token); }
            catch (OperationCanceledException) { return; }
        }
    }

    public static DropShadowEffect Shadow() => new() { BlurRadius = 14, ShadowDepth = 3, Opacity = .44 };

    public static void QuickLook(BitmapSource image, string? file = null)
    {
        var screen = PreferredScreen();
        Rect area = screen == null ? new Rect(0, 0, 1440, 900) : PixelRect(screen.PixelWorkArea);
        double dpi = screen?.Scale ?? 1;
        var size = BitmapUtil.PointSize(image);
        var fitted = Fit(new Size(size.Width * dpi, size.Height * dpi),
            new Rect(0, 0, area.Width * .88, area.Height * .82));
        var picture = new Image { Source = image, Stretch = Stretch.Uniform };
        RenderOptions.SetBitmapScalingMode(picture, BitmapScalingMode.HighQuality);
        var window = new Window
        {
            Title = file == null ? L("Quick Look") : Path.GetFileName(file),
            Background = Brushes.Black, Content = picture, ShowInTaskbar = false
        };
        window.PreviewKeyDown += (_, e) =>
        {
            if (e.Key is Key.Escape or Key.Space)
            {
                e.Handled = true;
                window.Close();
            }
        };
        window.SetPixelBounds(PixelFrame(Center(fitted.Size, area)));
        window.SetDarkTitleBar(true);
        window.MakeToolWindow();
        window.MakeKeyAndOrderFront();
        if (file != null && Path.GetExtension(file).Equals(".gif", StringComparison.OrdinalIgnoreCase))
            EditorPreviewPlayback.Start(window, picture, file);
    }
}
