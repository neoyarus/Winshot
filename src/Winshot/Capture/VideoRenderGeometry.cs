namespace Winshot;

public static class VideoRenderGeometry
{
    public readonly record struct Geometry(Size UprightSize, Size RenderSize, Matrix LayerTransform)
    {
        // Windows media and drawing surfaces are both top-left.
        public Matrix CoreImageTransform => LayerTransform;
    }

    public static Geometry? Layout(Size sourceSize, Matrix preferredTransform, Size? renderSize = null)
    {
        if (sourceSize.IsEmpty || sourceSize.Width <= 0 || sourceSize.Height <= 0 ||
            !double.IsFinite(sourceSize.Width) || !double.IsFinite(sourceSize.Height) ||
            !double.IsFinite(preferredTransform.Determinant) || Math.Abs(preferredTransform.Determinant) <= 0.000001)
            return null;
        var transformed = Rect.Transform(new Rect(new Point(), sourceSize), preferredTransform);
        var size = renderSize ?? transformed.Size;
        if (size.Width < 1 || size.Height < 1 || !double.IsFinite(size.Width) || !double.IsFinite(size.Height) ||
            size.Width >= int.MaxValue || size.Height >= int.MaxValue || !double.IsFinite(transformed.X) ||
            !double.IsFinite(transformed.Y) || transformed.Width <= 0 || transformed.Height <= 0) return null;
        preferredTransform.Translate(-transformed.X, -transformed.Y);
        preferredTransform.Scale(size.Width / transformed.Width, size.Height / transformed.Height);
        return new(transformed.Size, size, preferredTransform);
    }

    public static Matrix ZoomTransform(double zoom, Point translation, Size naturalSize, Size renderSize)
    {
        if (!(zoom > 1.0001) || !double.IsFinite(zoom) || !double.IsFinite(translation.X) || !double.IsFinite(translation.Y) ||
            !(naturalSize.Width > 0 && naturalSize.Height > 0 && renderSize.Width > 0 && renderSize.Height > 0))
            return Matrix.Identity;
        return new(zoom, 0, 0, zoom,
            renderSize.Width * (1 - zoom) / 2 + translation.X * renderSize.Width / naturalSize.Width * zoom,
            renderSize.Height * (1 - zoom) / 2 + translation.Y * renderSize.Height / naturalSize.Height * zoom);
    }

    public static Rect OverlayRect(Rect rect, Size naturalSize, Size renderSize, double zoom, Point translation) =>
        Rect.Transform(new Rect(rect.X * renderSize.Width, rect.Y * renderSize.Height,
            rect.Width * renderSize.Width, rect.Height * renderSize.Height), ZoomTransform(zoom, translation, naturalSize, renderSize));
}
