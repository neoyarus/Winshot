namespace Winshot.Tests;

public sealed class BeautifyRendererTests
{
    [Fact]
    public void UsesTheReferenceStyleOrderAndGeometryAtFullResolution()
    {
        var image = ServicesTestImage.Solid(Colors.White, 320, 160, 192);
        Assert.Equal(48, BeautifyRenderer.Styles.Count);
        Assert.Equal(18, BeautifyRenderer.Styles.Count(style => style.MeshDef is not null));
        Assert.Equal("Ultraviolet", BeautifyRenderer.Styles[0].Name);
        Assert.Equal("Ember Glow", BeautifyRenderer.Styles[17].Name);
        var config = new BeautifyConfig();
        Assert.Equal(new Rect(48, 76, 160, 80), BeautifyRenderer.ContentRect(BitmapUtil.PointSize(image), config));
        var rendered = BeautifyRenderer.Render(image, config);
        Assert.Equal(512, rendered.PixelWidth);
        Assert.Equal(408, rendered.PixelHeight);
        Assert.Equal(192, rendered.DpiX);
        Assert.Equal(Colors.White, BitmapUtil.PixelAt(rendered, 200, 200));
    }

    [Theory]
    [InlineData(BeautifyMode.Window, false)]
    [InlineData(BeautifyMode.Window, true)]
    [InlineData(BeautifyMode.Rounded, false)]
    public void DisabledBackgroundLeavesTransparentPaddingAndKeepsExistingShadow(BeautifyMode mode, bool snapped)
    {
        var original = ServicesTestImage.Solid(Colors.White, 128, 90);
        var config = new BeautifyConfig(mode, Padding: 42, ShadowRadius: 20, IsWindowSnap: snapped, BackgroundEnabled: false);
        var rendered = BeautifyRenderer.Render(original, config);
        Assert.Equal(0, BitmapUtil.PixelAt(rendered, 0, 0).A);
        Assert.Equal(255, BitmapUtil.PixelAt(rendered, 60, 100).A);
        int below = (int)BeautifyRenderer.ContentRect(BitmapUtil.PointSize(original), config).Bottom + 5;
        Assert.InRange(BitmapUtil.PixelAt(rendered, 95, below).A, 1, 254);

        var withoutShadow = BeautifyRenderer.Render(original, config with { ShadowRadius = 0 });
        Assert.Equal(0, BitmapUtil.PixelAt(withoutShadow, 95, below).A);
        var opaque = BeautifyRenderer.Render(original, config with { BackgroundEnabled = true });
        Assert.Equal(255, BitmapUtil.PixelAt(opaque, 0, 0).A);
        var jpeg = BitmapUtil.LoadFromBytes(ImageEncoder.EncodePixels(rendered, ImageEncoder.Format.Jpeg, 1)!);
        Assert.InRange(BitmapUtil.PixelAt(jpeg, 4, 4).R, 253, 255);
        Assert.InRange(BitmapUtil.PixelAt(jpeg, 95, below).R, 10, 250);
    }

    [Fact]
    public void ATransparentCaptureCastsNoOpaqueCasterRim()
    {
        var original = BitmapUtil.Empty(128, 90);
        var config = new BeautifyConfig(BeautifyMode.Rounded, BackgroundEnabled: false);
        var rendered = BeautifyRenderer.Render(original, config);
        Assert.Equal(0, BitmapUtil.PixelAt(rendered, 60, 60).A);
        Assert.Equal(0, BitmapUtil.PixelAt(rendered, 75, 145).A);
    }

    [Fact]
    public void ShadowParametersMatchTheReferenceBounds()
    {
        Assert.Equal(0, BeautifyRenderer.ShadowAlpha(0));
        Assert.Equal(0, BeautifyRenderer.ContactShadowAlpha(-2));
        Assert.Equal(.8, BeautifyRenderer.ShadowAlpha(100), 6);
        Assert.Equal(.5, BeautifyRenderer.ContactShadowAlpha(100), 6);
        Assert.Equal(18, BeautifyRenderer.ShadowOffset(100));
        Assert.Equal(10, BeautifyRenderer.ContactShadowOffset(100));
        Assert.Equal(16, BeautifyRenderer.ContactShadowBlur(100));
        Assert.True(BeautifyRenderer.ShadowAlpha(90) > BeautifyRenderer.ShadowAlpha(10));
    }
}
