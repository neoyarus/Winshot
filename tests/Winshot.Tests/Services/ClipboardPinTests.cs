using System.Text;
using System.Windows.Documents;

namespace Winshot.Tests;

public sealed class ClipboardPinTests
{
    [Fact]
    public void GeneratedHtmlKeepsFormattingAndStripsExternalResources()
    {
        const string input = """
            <html><head><meta http-equiv="refresh" content="0;url=https://example.test"/>
            <style>@import url(https://example.test/styles)</style></head><body>
            <p onclick="call()">Hello <strong>world</strong>
            <a href="https://example.test">safe link</a><img src="https://example.test/pixel">
            <iframe src="https://example.test/frame"></iframe><script>discard this</script>
            <span style="color:rgb(1, 2, 3); overflow:auto; background-image:url(https://example.test/again);
            font-size:400pt; text-decoration: underline; font-family:Segoe UI">test text</span></p>
            <table><tr><td colspan="2">Wide</td><td rowspan="999">Fallback</td></tr></table>
            <ol start="5"><li>List item</li></ol></body></html>
            """;
        string safe = Encoding.UTF8.GetString(ClipboardTextPinRenderer.SanitizedHTML(Encoding.UTF8.GetBytes(input)));
        Assert.Contains("<strong>world</strong>", safe);
        Assert.Contains("<span>safe link</span>", safe);
        Assert.Contains("color:rgb(1, 2, 3)", safe);
        Assert.Contains("font-size:96pt", safe);
        Assert.Contains("text-decoration:underline", safe);
        Assert.Contains("colspan=\"2\"", safe);
        Assert.Contains("start=\"5\"", safe);
        Assert.DoesNotContain("example.test", safe);
        Assert.DoesNotContain("onclick", safe);
        Assert.DoesNotContain("discard this", safe);
        Assert.DoesNotContain("rowspan", safe);
    }

    [Fact]
    public void RichInputSizeIsBoundedAndTruncationPreservesGraphemes()
    {
        const string emoji = "🧑🏽‍💻";
        string prefix = new('a', ClipboardTextPinRenderer.MaxCharacters - 1);
        var oversized = new byte[ClipboardHTML.MaximumInputBytes + 1];
        Assert.Empty(ClipboardTextPinRenderer.SanitizedHTML([]));
        Assert.Empty(ClipboardTextPinRenderer.SanitizedHTML(oversized));
        Assert.Empty(ClipboardTextPinRenderer.SanitizedHTML(Encoding.UTF8.GetBytes("<!ENTITY demo SYSTEM 'file:///test'>")));
        _ = ClipboardTextPinRenderer.SanitizedHTML([0xff, 0xfe, 0x00, 0x01]);

        var rich = Encoding.UTF8.GetString(ClipboardTextPinRenderer.SanitizedHTML(Encoding.UTF8.GetBytes("<p>" + prefix + emoji + "tail</p>")));
        Assert.Contains(prefix, rich);
        Assert.DoesNotContain("tail", rich);
        Assert.DoesNotContain("�", rich);
        Assert.Contains("…", rich);

        string plain = ClipboardTextPinRenderer.TruncatedForPinning(prefix + emoji + "tail");
        Assert.Equal(prefix + emoji + "\n…", plain);
    }

    [Fact]
    public void NativeClipboardHtmlReadsUtf8ByteOffsets()
    {
        const string start = "<html><body><p>Before €<!--StartFragment-->";
        const string fragment = "<strong>Pin réadable text</strong>";
        const string end = "<!--EndFragment-->After</p></body></html>";
        const string dummy = "Version:1.0\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n";
        int startOffset = dummy.Length + Encoding.UTF8.GetByteCount(start);
        int endOffset = startOffset + Encoding.UTF8.GetByteCount(fragment);
        string header = dummy.Replace("StartFragment:0000000000", $"StartFragment:{startOffset:D10}")
            .Replace("EndFragment:0000000000", $"EndFragment:{endOffset:D10}");
        string safe = Encoding.UTF8.GetString(ClipboardTextPinRenderer.SanitizedHTML(Encoding.UTF8.GetBytes(header + start + fragment + end)));
        Assert.Contains("<strong>Pin r&#233;adable text</strong>", safe);
        Assert.DoesNotContain("Before", safe);
        Assert.DoesNotContain("After", safe);
    }

    [Fact]
    public void HtmlAndRtfBothRenderAsImagesAndOversizedHtmlFallsBackToText()
    {
        ServicesTestImage.OnSta(() =>
        {
            var html = Encoding.UTF8.GetBytes("<p style=\"background-color:#f6c\"><b>Rich pin</b> <i>text</i></p>");
            var doc = Assert.IsType<FlowDocument>(ClipboardTextPinRenderer.AttributedStringFromHTML(html));
            Assert.Contains("Rich pin text", new TextRange(doc.ContentStart, doc.ContentEnd).Text);
            Assert.False(ClipboardTextPinRenderer.ContainsAttachments(doc));
            var rendered = Assert.IsAssignableFrom<BitmapSource>(ClipboardTextPinRenderer.Render(doc));
            Assert.Equal(Color.FromRgb(255, 102, 204), BitmapUtil.PixelAt(rendered, 0, 0));
            Assert.InRange(rendered.Width, 51, 300);
            Assert.InRange(rendered.Height, 46, 110);
            var pixels = BitmapUtil.GetBgraPixels(rendered, out _);
            Assert.Contains(Enumerable.Range(0, pixels.Length / 4), i => pixels[i * 4 + 2] <= 20 && pixels[i * 4 + 3] == 255);

            byte[] rtf = Encoding.ASCII.GetBytes(@"{\rtf1\ansi Hello \b world\b0.}");
            var rtfDoc = Assert.IsType<FlowDocument>(ClipboardTextPinRenderer.AttributedStringFromRTF(rtf));
            Assert.Contains("Hello world", new TextRange(rtfDoc.ContentStart, rtfDoc.ContentEnd).Text);
            Assert.NotNull(ClipboardTextPinRenderer.Render(rtfDoc));

            var item = new DataObject();
            item.SetData(DataFormats.Html, new byte[ClipboardHTML.MaximumInputBytes + 1], false);
            item.SetData(DataFormats.UnicodeText, "Plain clipboard text", false);
            var result = Assert.IsType<ClipboardPinResult.Image>(ClipboardPinService.Image(item));
            Assert.Equal(Colors.White, BitmapUtil.PixelAt(result.Value, 0, 0));
        });
    }

    [Fact]
    public void PinnedPngBeatsTextAndNativeDibKeepsTransparentPixels()
    {
        ServicesTestImage.OnSta(() =>
        {
            var color = Color.FromArgb(107, 223, 104, 31);
            var source = ServicesTestImage.Solid(color);
            var selected = new ImageEncoder.PreparedImage(source, ImageEncoder.Format.Png);
            var offers = ImageEncoder.ClipboardRepresentations(selected, false);
            var item = ImageEncoder.CreateImageDataObject(offers);
            item.SetText("ignore this text");
            Assert.Equal(color, BitmapUtil.PixelAt(Assert.IsType<ClipboardPinResult.Image>(ClipboardPinService.Image(item)).Value, 0, 0));
            var dib = ImageEncoder.CreateImageDataObject(offers.Where(offer => offer.Type == ImageEncoder.DibV5ClipboardFormat));
            Assert.Equal(color, BitmapUtil.PixelAt(Assert.IsType<ClipboardPinResult.Image>(ClipboardPinService.Image(dib)).Value, 0, 0));
            Assert.IsType<ClipboardPinResult.Unsupported>(ClipboardPinService.Image(new DataObject()));
        });
    }
}
