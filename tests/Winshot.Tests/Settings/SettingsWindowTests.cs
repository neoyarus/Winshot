using System.Collections.Generic;
using System.Linq;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;

namespace Winshot.Tests;

[Collection("Shortcut defaults")]
public class SettingsWindowTests : ShortcutDefaultsTest
{
    [Fact]
    public void CaptureAndRecordingControlsApplyTheSavedPreferencesImmediately()
    {
        KeyboardShortcutMatcherTests.RunSta(() =>
        {
            var settings = new SettingsWindowController();
            var content = settings.BuildWindowContent();
            settings.ShowTab("capture");

            var quickCapture = Control<ComboBox>(content, "Enter / Quick Capture:");
            Assert.Equal(1, quickCapture.SelectedIndex);
            quickCapture.SelectedIndex = 3;
            Assert.Equal(QuickCaptureMode.SaveAndCopyPath, QuickCaptureMode.Current);

            var copyPath = Control<CheckBox>(content, "Copy Path");
            copyPath.IsChecked = true;
            copyPath.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
            Assert.True(Defaults.Bool("copyPathAfterSave"));

            var format = Control<ComboBox>(content, "Image format:");
            var clipboardFormat = Control<CheckBox>(content, "Also copy to the clipboard in this format");
            Assert.False(clipboardFormat.IsEnabled);
            format.SelectedIndex = 1;
            Assert.Equal("jpeg", Defaults.String("imageFormat"));
            Assert.True(clipboardFormat.IsEnabled);

            settings.ShowTab("recording");
            var speed = Control<ComboBox>(content, "Scroll speed:");
            Assert.False(speed.IsEnabled);
            var autoScroll = Control<CheckBox>(content, "Auto-scroll (sends synthetic scroll events)");
            autoScroll.IsChecked = true;
            autoScroll.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
            Assert.True(Defaults.Bool("scrollAutoScrollEnabled"));
            Assert.True(speed.IsEnabled);
            speed.SelectedIndex = 3;
            Assert.Equal(4, Defaults.Integer("scrollAutoScrollSpeed"));

            Defaults.Set("webcamFreeCenter", new[] { .3, .4 });
            Control<ComboBox>(content, "Position:").SelectedIndex = 3;
            Assert.Equal("topLeft", Defaults.String("webcamPosition"));
            Assert.False(Defaults.Has("webcamFreeCenter"));
        });
    }

    [Fact]
    public void ToolTogglesPreserveOtherDefaultsAndTakeEffectBeforeRestart()
    {
        KeyboardShortcutMatcherTests.RunSta(() =>
        {
            var settings = new SettingsWindowController();
            var content = settings.BuildWindowContent();
            settings.ShowTab("tools");
            var pencil = Control<CheckBox>(content, "Pencil");
            var text = Control<CheckBox>(content, "Text");

            pencil.IsChecked = false;
            pencil.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
            text.IsChecked = false;
            text.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
            var enabled = Defaults.IntArray("enabledTools");
            Assert.NotNull(enabled);
            Assert.Contains((int)AnnotationTool.Line, enabled);
            Assert.DoesNotContain((int)AnnotationTool.Pencil, enabled);
            Assert.DoesNotContain((int)AnnotationTool.Text, enabled);
        });
    }

    private static T Control<T>(DependencyObject root, string label) where T : Control =>
        Descendants(root).OfType<T>().Single(control =>
            AutomationProperties.GetName(control) == Localization.L(label).Trim().TrimEnd(':'));

    private static IEnumerable<DependencyObject> Descendants(DependencyObject visual)
    {
        yield return visual;
        foreach (var child in LogicalTreeHelper.GetChildren(visual).OfType<DependencyObject>())
        foreach (var descendant in Descendants(child))
            yield return descendant;
    }
}
