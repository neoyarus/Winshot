using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Interop;
using System.Windows.Media.Effects;

namespace Winshot;

public static class PopoverHelper
{
    public enum Edge { Top, Bottom, Left, Right }

    private static Popup? activePopover;
    private static PopoverChrome? chrome;
    private static FrameworkElement? anchor;
    private static UIElement? focusBeforePopup;
    private static long? dismissedAt;
    private static DateTime lastDismissedAt = DateTime.MinValue;

    public static DateTime LastDismissedAt => lastDismissedAt;
    public static bool IsVisible => activePopover?.IsOpen == true;
    public static bool IsShown => IsVisible;

    public static void Show(FrameworkElement contentView, Size size, Rect relativeTo, FrameworkElement view,
        Edge preferredEdge = Edge.Bottom)
    {
        var previousFocus = focusBeforePopup ?? Keyboard.FocusedElement as UIElement;
        Dismiss();
        if (PresentationSource.FromVisual(view) == null) return;

        var host = new PopoverChrome(contentView, size, preferredEdge);
        var popup = new Popup
        {
            AllowsTransparency = true,
            StaysOpen = false,
            PopupAnimation = PopupAnimation.Fade,
            Placement = PlacementMode.Custom,
            PlacementTarget = view,
            PlacementRectangle = relativeTo.IsEmpty || relativeTo == default ? new Rect(view.RenderSize) : relativeTo,
            Child = host
        };
        popup.CustomPopupPlacementCallback = (_, targetSize, _) =>
        {
            var rect = popup.PlacementRectangle;
            var start = view.PointToScreen(rect.TopLeft);
            var end = view.PointToScreen(rect.BottomRight);
            var screen = ScreenInfo.FromGlobalPixel(new Point((start.X + end.X) / 2, (start.Y + end.Y) / 2));
            var dpi = VisualTreeHelper.GetDpi(view);
            var area = screen.PixelWorkArea;
            var workArea = new Rect((area.X - start.X) / dpi.DpiScaleX, (area.Y - start.Y) / dpi.DpiScaleY,
                area.Width / dpi.DpiScaleX, area.Height / dpi.DpiScaleY);
            Point point = host.Place(targetSize, workArea);
            return [new CustomPopupPlacement(point, PopupPrimaryAxis.None)];
        };
        host.KeyDown += (_, args) =>
        {
            if (args.Key != Key.Escape) return;
            args.Handled = true;
            Dismiss();
        };
        popup.Opened += (_, _) =>
        {
            PrepareWindow(host);
            Keyboard.Focus(host);
        };
        popup.Closed += (_, _) =>
        {
            if (activePopover != popup || popup.IsOpen) return;
            Reset(popup);
        };
        anchor = view;
        focusBeforePopup = previousFocus;
        view.Unloaded += AnchorUnloaded;
        activePopover = popup;
        chrome = host;
        popup.IsOpen = true;
    }

    public static void ShowAtPoint(FrameworkElement contentView, Size size, Point at, FrameworkElement parentView,
        Edge preferredEdge = Edge.Bottom) =>
        Show(contentView, size, new Rect(at.X - 1, at.Y - 1, 2, 2), parentView, preferredEdge);

    public static void Show(FrameworkElement contentView, Size size, Rect relativeTo, FrameworkElement view, PlacementMode preferredEdge) =>
        Show(contentView, size, relativeTo, view, ToEdge(preferredEdge));

    public static void ShowAtPoint(FrameworkElement contentView, Size size, Point at, FrameworkElement parentView,
        PlacementMode preferredEdge) =>
        ShowAtPoint(contentView, size, at, parentView, ToEdge(preferredEdge));

    private static Edge ToEdge(PlacementMode placement) => placement switch
    {
        PlacementMode.Top => Edge.Top,
        PlacementMode.Left => Edge.Left,
        PlacementMode.Right => Edge.Right,
        _ => Edge.Bottom
    };

    public static void Dismiss()
    {
        if (activePopover is not { } popup) return;
        popup.IsOpen = false;
        if (activePopover == popup) Reset(popup);
    }

    private static void Reset(Popup popup)
    {
        var host = chrome;
        var previousFocus = focusBeforePopup;
        bool restoreFocus = host?.IsKeyboardFocusWithin == true || Keyboard.FocusedElement == null;
        dismissedAt = Environment.TickCount64;
        lastDismissedAt = DateTime.UtcNow;
        activePopover = null;
        chrome = null;
        if (anchor != null) anchor.Unloaded -= AnchorUnloaded;
        anchor = null;
        focusBeforePopup = null;
        popup.Child = null;
        host?.DetachContent();
        popup.PlacementTarget = null;
        if (restoreFocus && previousFocus is { } element)
        {
            element.Dispatcher.BeginInvoke(() =>
            {
                if (activePopover == null && PresentationSource.FromVisual(element) != null &&
                    (Keyboard.FocusedElement == null || host?.IsKeyboardFocusWithin == true))
                    Keyboard.Focus(element);
            }, DispatcherPriority.Input);
        }
    }

    private static void AnchorUnloaded(object sender, RoutedEventArgs e) => Dismiss();

    public static bool WasRecentlyDismissed(double within = 0.25) =>
        dismissedAt is { } tick && Environment.TickCount64 - tick < within * 1000;

    public static bool ToggleClosedIfOpen()
    {
        if (!IsVisible && !WasRecentlyDismissed()) return false;
        Dismiss();
        return true;
    }

    public static bool IsMouseInsidePopover
    {
        get
        {
            if (chrome == null || PresentationSource.FromVisual(chrome) is not HwndSource source ||
                !Native.GetWindowRect(source.Handle, out var rect)) return false;
            var mouse = ScreenInfo.CursorGlobalPixel;
            return mouse.X >= rect.Left && mouse.X < rect.Right && mouse.Y >= rect.Top && mouse.Y < rect.Bottom;
        }
    }

    public static void RefreshAppearanceIfNeeded() => chrome?.Refresh();

    internal static void Resize(FrameworkElement content, Size size)
    {
        if (activePopover is not { } popup || chrome is not { } host || host.ContentView != content ||
            host.ContentSize == size) return;
        host.Resize(size);
        host.UpdateLayout();
        // Updating a placement property tells WPF to run the custom callback again.
        // Use a subpixel offset so the anchor rect remains stable.
        popup.HorizontalOffset = popup.HorizontalOffset == 0 ? 0.001 : 0;
    }

    internal static void PrepareWindow(Visual child)
    {
        if (PresentationSource.FromVisual(child) is not HwndSource source) return;
        Native.SetWindowPos(source.Handle, Native.HWND_TOPMOST, 0, 0, 0, 0,
            Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE | Native.SWP_NOOWNERZORDER);
        if (!Native.SetWindowDisplayAffinity(source.Handle, Native.WDA_EXCLUDEFROMCAPTURE))
        {
            child.Dispatcher.BeginInvoke(() =>
            {
                if (PresentationSource.FromVisual(child) is HwndSource current && current == source)
                    Native.SetWindowDisplayAffinity(current.Handle, Native.WDA_EXCLUDEFROMCAPTURE);
            }, DispatcherPriority.ContextIdle);
        }
    }

    internal static FrameworkElement Preview(FrameworkElement content, Size size, Edge edge = Edge.Bottom) =>
        new PopoverChrome(content, size, edge);

    private sealed class PopoverChrome : Grid
    {
        private const double Shade = 12;
        private const double Arrow = 8;
        private const double Radius = 8;
        private readonly PanelDrawing drawing;
        private readonly Border contentFrame;
        private readonly Edge preferredEdge;
        private Edge edge;
        private double arrowCenter;

        public PopoverChrome(FrameworkElement content, Size size, Edge preferredEdge)
        {
            ContentView = content;
            ContentSize = size;
            this.preferredEdge = preferredEdge;
            edge = preferredEdge;
            Cursor = Cursors.Arrow;
            Focusable = true;
            drawing = new PanelDrawing(this)
            {
                IsHitTestVisible = false,
                Effect = new DropShadowEffect { BlurRadius = 14, ShadowDepth = 2, Opacity = 0.3 }
            };
            Children.Add(drawing);
            contentFrame = new Border { Child = content };
            Children.Add(contentFrame);
            Resize(size);
            MacControls.ObserveColors(this, Refresh);
        }

        public FrameworkElement ContentView { get; }
        public Size ContentSize { get; private set; }
        public void DetachContent() => contentFrame.Child = null;

        public void Resize(Size size)
        {
            ContentSize = size;
            // Reserve the same arrow space on both axes. Flipping is independent of WPF's measure pass.
            Width = size.Width + 2 * (Shade + Arrow);
            Height = size.Height + 2 * (Shade + Arrow);
            contentFrame.Margin = new Thickness(Shade + Arrow);
            arrowCenter = edge is Edge.Bottom or Edge.Top ? size.Width / 2 : size.Height / 2;
            drawing.InvalidateVisual();
        }

        public Point Place(Size target, Rect work)
        {
            double inset = Shade + Arrow;
            double w = ContentSize.Width, h = ContentSize.Height;
            Edge opposite = preferredEdge switch
            {
                Edge.Top => Edge.Bottom,
                Edge.Bottom => Edge.Top,
                Edge.Left => Edge.Right,
                _ => Edge.Left
            };
            bool Fits(Edge candidate) => candidate switch
            {
                Edge.Top => -h - Arrow >= work.Top,
                Edge.Bottom => target.Height + h + Arrow <= work.Bottom,
                Edge.Left => -w - Arrow >= work.Left,
                _ => target.Width + w + Arrow <= work.Right
            };
            edge = !Fits(preferredEdge) && Fits(opposite) ? opposite : preferredEdge;
            double x = target.Width / 2 - w / 2, y = target.Height / 2 - h / 2;
            switch (edge)
            {
                case Edge.Top: y = -h - Arrow; break;
                case Edge.Bottom: y = target.Height + Arrow; break;
                case Edge.Left: x = -w - Arrow; break;
                case Edge.Right: x = target.Width + Arrow; break;
            }

            // Keep the visible panel on-screen and move its arrow along the clamped edge.
            x = Math.Clamp(x, work.Left, Math.Max(work.Left, work.Right - w));
            y = Math.Clamp(y, work.Top, Math.Max(work.Top, work.Bottom - h));
            bool horizontal = edge is Edge.Top or Edge.Bottom;
            double end = horizontal ? w : h;
            double margin = Math.Min(end / 2, Radius + Arrow);
            arrowCenter = Math.Clamp(horizontal ? target.Width / 2 - x : target.Height / 2 - y, margin, end - margin);
            drawing.InvalidateVisual();
            return new Point(x - inset, y - inset);
        }

        public void Refresh() => drawing.InvalidateVisual();

        private sealed class PanelDrawing(PopoverChrome owner) : FrameworkElement
        {
            protected override void OnRender(DrawingContext dc)
            {
                double inset = Shade + Arrow;
                var body = new Rect(inset, inset, owner.ContentSize.Width, owner.ContentSize.Height);
                double offset = inset + owner.arrowCenter;
                double baseWidth = Arrow;
                var triangle = owner.edge switch
                {
                    Edge.Top => MacControls.Polygon(new(offset - baseWidth, body.Bottom - 1),
                        new(offset, body.Bottom + Arrow), new(offset + baseWidth, body.Bottom - 1)),
                    Edge.Bottom => MacControls.Polygon(new(offset - baseWidth, body.Top + 1),
                        new(offset, body.Top - Arrow), new(offset + baseWidth, body.Top + 1)),
                    Edge.Left => MacControls.Polygon(new(body.Right - 1, offset - baseWidth),
                        new(body.Right + Arrow, offset), new(body.Right - 1, offset + baseWidth)),
                    _ => MacControls.Polygon(new(body.Left + 1, offset - baseWidth),
                        new(body.Left - Arrow, offset), new(body.Left + 1, offset + baseWidth))
                };
                var shape = Geometry.Combine(new RectangleGeometry(body, Radius, Radius), triangle, GeometryCombineMode.Union, null);
                dc.DrawGeometry(MacControls.Brush(ToolbarLayout.BgColor),
                    MacControls.Pen(ToolbarLayout.IconColor.WithAlpha(0.17), 1), shape);
            }
        }
    }
}
