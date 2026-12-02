using System.Runtime.CompilerServices;

namespace Winshot;

public enum ImageEffectPreset { None, Noir, Mono, Sepia, Chrome, Fade, Instant, Vivid }

public static class ImageEffectPresetExtensions
{
    extension(ImageEffectPreset preset)
    {
        public string DisplayName => preset switch
        {
            ImageEffectPreset.Noir => L("Noir"),
            ImageEffectPreset.Mono => L("Mono"),
            ImageEffectPreset.Sepia => L("Sepia"),
            ImageEffectPreset.Chrome => L("Chrome"),
            ImageEffectPreset.Fade => L("Fade"),
            ImageEffectPreset.Instant => L("Instant"),
            ImageEffectPreset.Vivid => L("Vivid"),
            _ => L("None")
        };
    }
}

public sealed record ImageEffectsConfig(ImageEffectPreset Preset = ImageEffectPreset.None, float Brightness = 0,
    float Contrast = 1, float Saturation = 1, float Sharpness = 0)
{
    public bool IsIdentity => Preset == ImageEffectPreset.None && Brightness == 0 && Contrast == 1 && Saturation == 1 && Sharpness == 0;
}

public static class ImageEffects
{
    private static readonly ConditionalWeakTable<BitmapSource, PreviewSource> PreviewSources = new();

    public static BitmapSource Apply(BitmapSource image, ImageEffectsConfig config)
    {
        if (config.IsIdentity)
            return image;

        var settings = config with
        {
            Brightness = SavedCaptureValidation.Bounded(config.Brightness, -.5f, .5f, 0),
            Contrast = SavedCaptureValidation.Bounded(config.Contrast, .5f, 2, 1),
            Saturation = SavedCaptureValidation.Bounded(config.Saturation, 0, 2, 1),
            Sharpness = SavedCaptureValidation.Bounded(config.Sharpness, 0, 2, 0)
        };
        int width = image.PixelWidth, height = image.PixelHeight;
        var pixels = BitmapUtil.GetBgraPixels(image, out int stride);
        Parallel.For(0, height, y =>
        {
            int end = (y + 1) * stride;
            for (int i = y * stride; i < end; i += 4)
            {
                float r = pixels[i + 2] / 255f, g = pixels[i + 1] / 255f, b = pixels[i] / 255f;
                ApplyPreset(settings.Preset, ref r, ref g, ref b);
                if (settings.Preset != ImageEffectPreset.Vivid)
                    ApplyColorControls(settings.Brightness, settings.Contrast, settings.Saturation, ref r, ref g, ref b);
                pixels[i] = ToByte(b);
                pixels[i + 1] = ToByte(g);
                pixels[i + 2] = ToByte(r);
            }
        });
        if (settings.Sharpness > 0)
            pixels = SharpenLuminance(pixels, width, height, settings.Sharpness);
        var result = BitmapSource.Create(width, height, image.DpiX, image.DpiY, PixelFormats.Bgra32, null, pixels, stride);
        result.Freeze();
        return result;
    }

    /// <summary>Render an effects preview within the supplied pixel budget, retaining the source's logical size.</summary>
    public static BitmapSource ApplyPreview(BitmapSource image, ImageEffectsConfig config, int maxDimension = 1280)
    {
        ArgumentOutOfRangeException.ThrowIfLessThan(maxDimension, 1);
        int longest = Math.Max(image.PixelWidth, image.PixelHeight);
        if (longest <= maxDimension)
            return Apply(image, config);
        var preview = image.IsFrozen
            ? PreviewSources.GetOrCreateValue(image).Get(image, maxDimension, longest)
            : ResizePreview(image, maxDimension, longest);
        return Apply(preview, config);
    }

    private static BitmapSource ResizePreview(BitmapSource source, int maxDimension, int longest)
    {
        double factor = (double)maxDimension / longest;
        return BitmapUtil.Resize(source, Math.Max(1, (int)Math.Round(source.PixelWidth * factor)),
            Math.Max(1, (int)Math.Round(source.PixelHeight * factor)), source.DpiX * factor);
    }

    private sealed class PreviewSource
    {
        private BitmapSource? image;
        private int dimension;

        internal BitmapSource Get(BitmapSource source, int maxDimension, int longest)
        {
            lock (this)
            {
                if (image is null || dimension != maxDimension)
                {
                    image = ResizePreview(source, maxDimension, longest);
                    dimension = maxDimension;
                }
                return image;
            }
        }
    }

    public static BitmapSource PresetSwatch(ImageEffectPreset preset, double size)
    {
        var sample = BitmapUtil.Render(new Size(size, size), 2, dc =>
        {
            var stops = new GradientStopCollection
            {
                new(ColorExtensions.RGBA(.2, .5, .9), 0),
                new(ColorExtensions.RGBA(.9, .6, .3), .5),
                new(ColorExtensions.RGBA(.3, .8, .5), 1)
            };
            var brush = new LinearGradientBrush(stops, new Point(1, 1), new Point(0, 0));
            brush.Freeze();
            dc.DrawRectangle(brush, null, new Rect(0, 0, size, size));
            dc.DrawEllipse(Colors.White.WithAlpha(.8).ToBrush(), null, new Point(size * .325, size * .525), size * .175, size * .175);
            dc.DrawRectangle(ColorExtensions.White(.2, .6).ToBrush(), null, new Rect(size * .55, size * .3, size * .3, size * .5));
        });
        return Apply(sample, new ImageEffectsConfig(preset));
    }

    private static void ApplyColorControls(float brightness, float contrast, float saturation, ref float r, ref float g, ref float b)
    {
        float y = Luma(r, g, b);
        r = (y + (r - y) * saturation - .5f) * contrast + .5f + brightness;
        g = (y + (g - y) * saturation - .5f) * contrast + .5f + brightness;
        b = (y + (b - y) * saturation - .5f) * contrast + .5f + brightness;
    }

    private static void ApplyPreset(ImageEffectPreset preset, ref float r, ref float g, ref float b)
    {
        switch (preset)
        {
            case ImageEffectPreset.Noir:
                float noir = .34f * r + .54f * g + .12f * b;
                noir += .85f * noir * (1 - noir) * (2 * noir - 1);
                r = g = b = Math.Clamp((noir - .5f) * 1.25f + .5f, 0, 1);
                break;
            case ImageEffectPreset.Mono:
                r = g = b = Luma(r, g, b);
                break;
            case ImageEffectPreset.Sepia:
                (r, g, b) = (.2f * r + .8f * (.393f * r + .769f * g + .189f * b),
                    .2f * g + .8f * (.349f * r + .686f * g + .168f * b),
                    .2f * b + .8f * (.272f * r + .534f * g + .131f * b));
                break;
            case ImageEffectPreset.Chrome:
                ApplyColorControls(0, 1.14f, 1.27f, ref r, ref g, ref b);
                r = 1.03f * r + .01f;
                g = 1.01f * g;
                b = 1.03f * b - .012f;
                break;
            case ImageEffectPreset.Fade:
                ApplyColorControls(.025f, .79f, .72f, ref r, ref g, ref b);
                r += .02f * (1 - r);
                g += .02f * (1 - g);
                b += .045f * (1 - b);
                break;
            case ImageEffectPreset.Instant:
                ApplyColorControls(.017f, .94f, .83f, ref r, ref g, ref b);
                r = 1.01f * r + .055f * (1 - r);
                g = .99f * g + .035f * (1 - g);
                b = .9f * b + .065f * (1 - b);
                break;
            case ImageEffectPreset.Vivid:
                ApplyColorControls(0, 1.2f, 1.5f, ref r, ref g, ref b);
                break;
        }
    }

    private static byte[] SharpenLuminance(byte[] pixels, int width, int height, float sharpness)
    {
        int stride = width * 4;
        var luma = new float[width * height];
        Parallel.For(0, height, y =>
        {
            for (int x = 0; x < width; x++)
            {
                int i = y * stride + x * 4;
                luma[y * width + x] = Luma(pixels[i + 2], pixels[i + 1], pixels[i]) * pixels[i + 3] / (255f * 255f);
            }
        });
        Parallel.For(0, height, y =>
        {
            int above = Math.Max(0, y - 1) * width, below = Math.Min(height - 1, y + 1) * width;
            int row = y * width;
            for (int x = 0; x < width; x++)
            {
                int pixel = row + x, i = pixel * 4;
                float average = (luma[above + x] + luma[below + x] +
                    luma[row + Math.Max(0, x - 1)] + luma[row + Math.Min(width - 1, x + 1)]) * .25f;
                float boost = sharpness * (luma[pixel] - average);
                pixels[i] = ToByte(pixels[i] / 255f + boost);
                pixels[i + 1] = ToByte(pixels[i + 1] / 255f + boost);
                pixels[i + 2] = ToByte(pixels[i + 2] / 255f + boost);
            }
        });
        return pixels;
    }

    private static byte ToByte(float value) => (byte)Math.Clamp((int)(value * 255 + .5f), 0, 255);
    private static float Luma(float r, float g, float b) => .2126f * r + .7152f * g + .0722f * b;
}
