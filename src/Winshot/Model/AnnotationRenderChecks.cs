namespace Winshot;

public static class AnnotationRenderChecks
{
    [SelfTestCheck("model.render")]
    public static string Render(string outDir)
    {
        const int width = 940, height = 660;
        var canvas = new Rect(0, 0, width, height);
        var source = BitmapUtil.Render(canvas.Size, 1, dc =>
        {
            dc.DrawRectangle(new LinearGradientBrush(Color.FromRgb(235, 243, 250), Color.FromRgb(167, 200, 209), 50), null, canvas);
            for (int i = 0; i < 4; i++)
            {
                double x = 25 + 150 * i;
                var background = new Rect(x, 372, 136, 126);
                dc.DrawRoundedRectangle(Brushes.White, null, background, 6, 6);
                dc.DrawRoundedRectangle(MacColors.SystemBlue.WithAlpha(.85).ToBrush(), null, new Rect(x + 10, 382, 115, 22), 3, 3);
                for (int row = 0; row < 8; row++)
                {
                    var a = new Point(x + 13, 413 + 8 * row);
                    dc.DrawLine(new Pen(Brushes.DarkSlateGray, 2), a, a + new Vector(82 - row % 3 * 14, 0));
                }
            }
            for (int row = 0; row < 11; row++)
                for (int col = 0; col < 12; col++)
                    dc.DrawRectangle(((row + col) % 2 == 0 ? MacColors.SystemTeal : MacColors.SystemBlue).ToBrush(), null,
                        new Rect(657 + col * 15, 374 + row * 15, 15, 15));
        });

        Annotation Make(AnnotationTool tool, double x, double y, double endX, double endY, Color color, double stroke = 4)
            => new(tool, new Point(x, y), new Point(endX, endY), color, stroke);

        List<Annotation> annotations = [];
        var blue = Color.FromRgb(27, 95, 186);
        var red = MacColors.SystemRed;
        var purple = Color.FromRgb(111, 55, 174);
        foreach (var style in Enum.GetValues<ArrowStyle>())
        {
            double x = 29 + (int)style * 150;
            var arrow = Make(AnnotationTool.Arrow, x, 62, x + 112, 38, red);
            arrow.ArrowStyle = style;
            arrow.ArrowReversed = style == ArrowStyle.Tail;
            arrow.LineStyle = style == ArrowStyle.Open ? LineStyle.Dashed : LineStyle.Solid;
            arrow.OutlineColor = style is ArrowStyle.Double or ArrowStyle.Sketchy ? Colors.White : null;
            arrow.RandomSeed = 73;
            if (style is ArrowStyle.Thick or ArrowStyle.Double)
                arrow.AnchorPoints = [arrow.StartPoint, new Point(x + 47, 87), arrow.EndPoint];
            if (style == ArrowStyle.Sketchy)
                arrow.ControlPoint = new Point(x + 46, 85);
            annotations.Add(arrow);
        }

        foreach (var style in Enum.GetValues<LineStyle>())
        {
            double x = 31 + (int)style * 160;
            var line = Make(AnnotationTool.Line, x, 133, x + 120, 123, blue, 3);
            line.LineStyle = style;
            line.ControlPoint = new Point(x + 43, 165);
            annotations.Add(line);
        }
        var pencil = Make(AnnotationTool.Pencil, 525, 136, 690, 139, purple.WithAlpha(.82), 9);
        pencil.Points = [new(525, 136), new(545, 122), new(565, 130), new(580, 155), new(600, 156), new(625, 130), new(650, 121), new(690, 139)];
        pencil.Pressures = [.1, .2, .4, 1, .8, .7, .4, .2];
        annotations.Add(pencil);
        var marker = Make(AnnotationTool.Marker, 732, 143, 897, 138, MacColors.SystemYellow, 6);
        marker.Points = [new(732, 143), new(767, 133), new(828, 142), new(897, 138)];
        annotations.Add(marker);

        foreach (var fill in Enum.GetValues<RectFillStyle>())
        {
            double x = 35 + (int)fill * 142;
            var rect = Make(AnnotationTool.Rectangle, x, 190, x + 104, 243, purple, 4);
            rect.RectFillStyle = fill;
            rect.RectCornerRadius = fill == RectFillStyle.Stroke ? 0 : 12;
            rect.Rotation = fill == RectFillStyle.StrokeAndFill ? -.21 : 0;
            rect.LineStyle = fill == RectFillStyle.Stroke ? LineStyle.Dotted : LineStyle.Solid;
            annotations.Add(rect);

            x += 450;
            var oval = Make(AnnotationTool.Ellipse, x, 190, x + 104, 243, blue, 4);
            oval.RectFillStyle = fill;
            oval.LineStyle = fill == RectFillStyle.Stroke ? LineStyle.Dashed : LineStyle.Solid;
            oval.Rotation = fill == RectFillStyle.StrokeAndFill ? .31 : 0;
            annotations.Add(oval);
        }
        annotations.Add(Make(AnnotationTool.FilledRectangle, 803, 286, 883, 330, Colors.Black));

        var text = Make(AnnotationTool.Text, 48, 282, 267, 331, Colors.White);
        text.TextDrawRect = text.BoundingRect;
        text.Rotation = -.08;
        text.FontSize = 23;
        text.AttributedText = new([new("Rich", FontSize: 26, Bold: true, Foreground: Colors.White),
            new(" text", FontSize: 23, Italic: true, Underline: true, Foreground: MacColors.SystemYellow)]);
        text.Text = text.AttributedText.Text;
        text.TextBgColor = purple.WithAlpha(.7);
        text.TextOutlineColor = Colors.White;
        text.TextGlyphStrokeColor = Colors.Black;
        text.TextImage = OutlineTextRenderer.RenderImage(text.AttributedText, text.TextDrawRect.Size, 4, text.TextGlyphStrokeColor, text.FontSize);
        annotations.Add(text);
        var number = Make(AnnotationTool.Number, 326, 306, 401, 286, red, 5);
        number.Number = 14;
        number.NumberFormat = NumberFormat.Roman;
        number.OutlineColor = Colors.White;
        annotations.Add(number);
        var stamp = Make(AnnotationTool.Stamp, 449, 260, 529, 340, Colors.Transparent);
        stamp.StampImage = StampEmojis.RenderEmoji("🎯");
        annotations.Add(stamp);
        var translate = Make(AnnotationTool.TranslateOverlay, 563, 282, 686, 326, Colors.White);
        translate.Text = "Translated text";
        translate.FontSize = 16;
        annotations.Add(translate);
        var ruler = Make(AnnotationTool.Measure, 707, 356, 889, 343, purple);
        ruler.MeasureCalibration = new MeasureCalibration(25, MeasureUnit.Centimeters);
        annotations.Add(ruler);

        foreach (var mode in Enum.GetValues<CensorMode>())
        {
            double x = 29 + 150 * (int)mode;
            var censor = Make(mode == CensorMode.Blur ? AnnotationTool.Blur : AnnotationTool.Pixelate,
                x + 19, 416, x + 111, 466, Colors.DarkSlateGray);
            censor.CensorMode = mode;
            censor.SourceImage = source;
            censor.SourceImageBounds = canvas;
            censor.BakePixelate();
            if (censor.BakedBlurNSImage is null)
                throw new InvalidOperationException($"The {mode} censor did not bake.");
            annotations.Add(censor);
        }

        var loupe = Make(AnnotationTool.Loupe, 726, 449, 840, 563, red);
        loupe.SourceImage = source;
        loupe.SourceImageBounds = canvas;
        loupe.LoupeSourceRect = new Rect(651, 397, 57, 57);
        loupe.LoupeOutlineEnabled = true;
        loupe.OutlineColor = red;
        loupe.BakeLoupe();
        annotations.Add(loupe);

        var spot = Make(AnnotationTool.Highlight, 70, 563, 205, 618, Colors.Black);
        spot.LineStyle = LineStyle.Dashed;
        var overlappingSpot = Make(AnnotationTool.Highlight, 166, 585, 259, 631, Colors.Black);
        annotations.Add(spot);
        annotations.Add(overlappingSpot);

        var wheel = new ColorWheelRenderer();
        wheel.Show(new Point(488, 568));
        wheel.UpdateHover(new Point(416, 568));

        var image = BitmapUtil.Render(canvas.Size, 1.5, dc =>
        {
            dc.DrawImage(source, canvas);
            Annotation.DrawHighlightDim(dc, annotations, new Rect(24, 529, 275, 117));
            foreach (var annotation in annotations)
                annotation.Draw(dc, 1);
            pencil.DrawSelectionHighlight(dc, blue, 1.5);
            wheel.Draw(dc, wheel.Colors[15], 1.5);
        });
        SelfTest.SavePng(image, Path.Combine(outDir, "model-annotations.png"));
        return $"{annotations.Count} annotations and the radial color wheel";
    }
}
