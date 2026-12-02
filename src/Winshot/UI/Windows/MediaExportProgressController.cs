using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Media.Animation;

namespace Winshot;

public sealed class MediaExportProgressController
{
    private static readonly Dictionary<Guid, MediaExportProgressController> active = [];
    private readonly MediaExportCoordinator.Job job;
    private Window? panel;
    private readonly TextBlock label;
    private readonly ProgressBar progress;
    private readonly Button cancelButton;
    private readonly Grid content;

    public static void Show(MediaExportCoordinator.Job job)
    {
        MainThread.AsyncAfter(.25, () =>
        {
            if (job.IsFinished || active.ContainsKey(job.Id)) return;
            var controller = new MediaExportProgressController(job);
            active.Add(job.Id, controller);
            controller.Show();
        });
    }

    private MediaExportProgressController(MediaExportCoordinator.Job job)
    {
        this.job = job;
        (content, label, progress, cancelButton) = CreateView(job.Status, job.Cancel);
    }

    private void Show()
    {
        panel = new Window
        {
            Title = job.Title, Content = content, Width = 420, Height = 130,
            WindowStyle = WindowStyle.ToolWindow, ResizeMode = ResizeMode.NoResize,
            ShowActivated = false, ShowInTaskbar = false, SizeToContent = SizeToContent.WidthAndHeight
        };
        panel.SourceInitialized += (_, _) =>
        {
            panel.MakeToolWindow();
            panel.SetDarkTitleBar(SystemAppearance.IsDarkMode);
        };
        panel.Closing += (_, e) =>
        {
            if (job.IsFinished) return;
            e.Cancel = true;
            job.Cancel();
        };
        panel.KeyDown += (_, e) =>
        {
            if (e.Key != Key.Escape) return;
            job.Cancel();
            e.Handled = true;
        };
        if (EditorWindowChrome.PreferredScreen() is { } screen)
        {
            var bounds = EditorWindowChrome.Center(new Size(420 * screen.Scale, 130 * screen.Scale),
                EditorWindowChrome.PixelRect(screen.PixelWorkArea));
            panel.SetPixelBounds(EditorWindowChrome.PixelFrame(bounds));
        }
        else panel.WindowStartupLocation = WindowStartupLocation.CenterScreen;
        job.OnChange += Update;
        panel.Show();
        Update();
    }

    private void Update()
    {
        if (!MainThread.IsMain) { MainThread.Async(Update); return; }
        if (job.IsFinished)
        {
            job.OnChange -= Update;
            panel?.Close();
            panel = null;
            active.Remove(job.Id);
            AppController.Shared.ReturnFocusIfNeeded();
            return;
        }

        label.Text = job.IsCancelling ? L("Cancelling...") : job.Status;
        if (job.Progress is { } fraction && !job.IsCancelling)
        {
            progress.IsIndeterminate = false;
            progress.Value = fraction;
            label.Text += $" {(int)(fraction * 100)}%";
        }
        else progress.IsIndeterminate = true;
        AutomationProperties.SetName(progress, label.Text);
        cancelButton.IsEnabled = job.CanCancel;
    }

    private static (Grid, TextBlock, ProgressBar, Button) CreateView(string status, Action cancel)
    {
        bool dark = SystemAppearance.IsDarkMode;
        var surface = (dark ? ColorExtensions.White(.15, 1) : ColorExtensions.White(.96, 1)).ToBrush();
        var content = new Grid { Width = 420, Height = 130, Background = surface };
        var label = EditorWindowChrome.Label(status, 13, dark ? Colors.White : Colors.Black);
        label.TextTrimming = TextTrimming.CharacterEllipsis;
        label.VerticalAlignment = VerticalAlignment.Top;
        label.Margin = new Thickness(20, 18, 20, 0);
        content.Children.Add(label);

        var progress = new ExportProgressBar
        {
            Height = 8, Minimum = 0, Maximum = 1, IsIndeterminate = true, VerticalAlignment = VerticalAlignment.Top,
            Margin = new Thickness(20, 49, 20, 0), Template = ProgressTemplate(dark)
        };
        AutomationProperties.SetName(progress, status);
        content.Children.Add(progress);

        var button = new Button
        {
            Content = L("Cancel"), FontFamily = UIFonts.System, FontSize = 13, MinWidth = 64, Height = 24,
            HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Bottom,
            Margin = new Thickness(0, 0, 16, 12)
        };
        button.Click += (_, _) => cancel();
        content.Children.Add(button);
        return (content, label, progress, button);
    }

    private static ControlTemplate ProgressTemplate(bool dark)
    {
        var track = new FrameworkElementFactory(typeof(Border), "PART_Track");
        track.SetValue(Border.BackgroundProperty, (dark ? Colors.White : Colors.Black).WithAlpha(.14).ToBrush());
        track.SetValue(Border.CornerRadiusProperty, new CornerRadius(4));
        track.SetValue(UIElement.ClipToBoundsProperty, true);
        var indicator = new FrameworkElementFactory(typeof(Border), "PART_Indicator");
        indicator.SetValue(Border.BackgroundProperty, SystemAppearance.AccentColor.ToBrush());
        indicator.SetValue(Border.CornerRadiusProperty, new CornerRadius(4));
        indicator.SetValue(FrameworkElement.HorizontalAlignmentProperty, HorizontalAlignment.Left);
        track.AppendChild(indicator);
        return new ControlTemplate(typeof(ProgressBar)) { VisualTree = track };
    }

    private sealed class ExportProgressBar : ProgressBar
    {
        private FrameworkElement? indicator;

        public ExportProgressBar()
        {
            Loaded += (_, _) => UpdateAnimation();
            Unloaded += (_, _) => indicator?.BeginAnimation(OpacityProperty, null);
        }

        public override void OnApplyTemplate()
        {
            base.OnApplyTemplate();
            indicator = GetTemplateChild("PART_Indicator") as FrameworkElement;
            UpdateAnimation();
        }

        protected override void OnPropertyChanged(DependencyPropertyChangedEventArgs e)
        {
            base.OnPropertyChanged(e);
            if (e.Property == IsIndeterminateProperty) UpdateAnimation();
        }

        private void UpdateAnimation()
        {
            if (indicator == null) return;
            var pulse = IsLoaded && IsIndeterminate
                ? new DoubleAnimation(.25, 1, TimeSpan.FromSeconds(.65))
                {
                    AutoReverse = true, RepeatBehavior = RepeatBehavior.Forever
                }
                : null;
            indicator.BeginAnimation(OpacityProperty, pulse);
        }
    }

    internal static FrameworkElement RenderView()
    {
        var (view, text, bar, _) = CreateView(L("Saving...") + " 40%", () => { });
        bar.IsIndeterminate = false;
        bar.Value = .4;
        return view;
    }
}
