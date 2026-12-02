using System.Windows.Controls;

namespace Winshot;

public sealed partial class SettingsWindowController
{
    private FrameworkElement MakeRecordingTabView()
    {
        var (scroll, stack) = Pane(top: 0);
        Heading(stack, L("Output"));
        int[] frameRates = [15, 24, 30, 60, 120];
        int rate = Array.IndexOf(frameRates, Defaults.Integer("recordingFPS", 30));
        Put(stack, Row(L("Frame rate:"), Popup([L("15 fps"), L("24 fps"), L("30 fps"), L("60 fps"), L("120 fps")],
            rate < 0 ? 2 : rate, i => SetInteger("recordingFPS", frameRates[i]))), 8);
        AddSaveFolder(stack, recording: true);
        AddFilenameTemplate(stack, recording: true, bottom: 20);

        Heading(stack, L("Behavior"));
        Put(stack, Row(L("When done:"), StringPopup("recordingOnStop",
        [
            ("editor", L("Open editor")), ("finder", L("Show in Finder")),
            ("clipboard", L("Copy to clipboard")), ("save", L("Save + copy to clipboard")),
        ])), 8);
        AddToggle(stack, L("Editable pointer, clicks and keystrokes"), "recordEditablePointer", true, 0);
        var pointerNote = Note(L("When recordings open in the editor, the pointer is recorded separately so you can smooth, resize, restyle or hide it, and add zooms that follow it."));
        pointerNote.MaxWidth = 420;
        Put(stack, Indented(pointerNote), 10);
        AddToggle(stack, L("Hide recording controls"), "hideRecordingHUD", spacing: 0);
        Put(stack, Indented(Note(L("Stop recording from the menu bar icon instead."))), 20);

        Heading(stack, L("Webcam"));
        Put(stack, Row(L("Position:"), StringPopup("webcamPosition", CornerChoices(), value =>
        {
            Defaults.Set("webcamPosition", value);
            Defaults.Remove("webcamFreeCenter");
        })), 8);
        double legacySize = Defaults.String("webcamSize") switch
        {
            "small" => 80, "large" => 160, "xlarge" => 220, _ => 120,
        };
        double size = Defaults.Double("webcamSizePoints", legacySize);
        size = double.IsFinite(size) ? Math.Clamp(size, 80, 480) : legacySize;
        var sizeLabel = Text($"{(int)size} px", 11, mono: true);
        sizeLabel.Width = 52;
        sizeLabel.TextAlignment = TextAlignment.Right;
        var slider = Slider(size, 80, 480, 220, value =>
        {
            var pixels = (int)Math.Round(value, MidpointRounding.AwayFromZero);
            Defaults.Set("webcamSizePoints", (double)pixels);
            sizeLabel.Text = $"{pixels} px";
        });
        slider.TickFrequency = 1;
        slider.IsSnapToTickEnabled = true;
        Put(stack, Row(L("Size:"), slider, sizeLabel), 8);
        Put(stack, Row(L("Shape:"), StringPopup("webcamShape",
            [("circle", L("Circle")), ("roundedRect", L("Rounded Rectangle"))])), 8);
        Put(stack, Toggle(L("Snap webcam to corners when moved"), "webcamSnapToCorners", true), 20);

        Heading(stack, L("Scroll Capture"));
        var speed = Popup([L("Slow"), L("Medium"), L("Fast"), L("Very fast")],
            Math.Clamp(Defaults.Integer("scrollAutoScrollSpeed", 3), 1, 4) - 1,
            i => SetInteger("scrollAutoScrollSpeed", i + 1));
        speed.IsEnabled = Defaults.Bool("scrollAutoScrollEnabled");
        Put(stack, Toggle(L("Auto-scroll (sends synthetic scroll events)"), "scrollAutoScrollEnabled",
            changed: enabled => speed.IsEnabled = enabled), 8);
        Put(stack, Row(L("Scroll speed:"), speed), 8);
        var height = Stepper(Defaults.Integer("scrollMaxHeight", 30000), 0, 100000, 5000, 60,
            px => SetInteger("scrollMaxHeight", px), mono: true, wraps: false);
        Put(stack, Row(L("Max height:"), height.Field, height.Buttons, Note(L("px (0 = unlimited)"), 11)), 8);
        Put(stack, Toggle(L("Detect fixed/sticky headers"), "scrollFrozenDetection", true), 20);

        return scroll;
    }
}
