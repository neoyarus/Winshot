using System.Text;
using System.Text.Json.Nodes;

namespace Winshot.Tests;

[Collection(ServicesDefaultsCollection.Name)]
public sealed class SettingsPortabilityTests
{
    [Theory]
    [InlineData("imgbbAPIKey", false)]
    [InlineData("futureProviderToken", false)]
    [InlineData("s3Region", false)]
    [InlineData("s3CustomPrefix", false)]
    [InlineData("gdriveUserEmail", false)]
    [InlineData("imgbbUploads", false)]
    [InlineData("saveDirectory", false)]
    [InlineData("recordingSaveDirectoryBookmark", false)]
    [InlineData("lastSelectionRect", false)]
    [InlineData("selectedMicDeviceUID", false)]
    [InlineData("knownToolRawValues", false)]
    [InlineData("shouldShowRSVPDataDetectors", false)]
    [InlineData("Country", false)]
    [InlineData("METAL_DEVICE_WRAPPER_TYPE", false)]
    [InlineData("com.apple.system", false)]
    [InlineData("9lives", false)]
    [InlineData("SUEnableAutomaticChecks", true)]
    [InlineData("beautify_enabled", true)]
    [InlineData("historySize", true)]
    [InlineData("enabledTools", true)]
    [InlineData("clipboardIncludesImageFormat", true)]
    public void UsesTheMacshotSettingsFilter(string key, bool portable) => Assert.Equal(portable, SettingsPortability.IsPortable(key));

    [Fact]
    public async Task ExportAndImportReplacePortableValuesButPreserveLocalPreferencesAndSecrets()
    {
        using var prefs = new ServicesTestDefaults();
        using var directory = new ServicesTestDirectory();
        Defaults.Set("imageFormat", "webp");
        Defaults.Set("beautifyCustomBgImageData", new byte[] { 1, 2, 3, 4 });
        Defaults.Set("imgbbAPIKey", "private");
        Defaults.Set("saveDirectory", @"C:\local");
        var result = await SettingsPortability.ExportToFile(directory.At("portable.json"));
        Assert.Equal(2, result.KeyCount);
        var root = JsonNode.Parse(result.Data)!;
        Assert.Equal(SettingsPortability.FileType, (string?)root["type"]);
        var settings = root["settings"]!.AsObject();
        Assert.All(settings, pair => Assert.True(SettingsPortability.IsPortable(pair.Key)));
        Assert.NotNull(settings["beautifyCustomBgImageData"]!["__macshotData__"]);

        Defaults.Set("imageFormat", "jpeg");
        Defaults.Set("downscaleRetina", true);
        Defaults.Set("imgbbAPIKey", "new private key");
        settings["imgbbAPIKey"] = "outside value";
        settings["saveDirectory"] = "outside path";
        File.WriteAllText(directory.At("portable.json"), root.ToJsonString());

        var imported = await SettingsPortability.ImportFromFile(directory.At("portable.json"));
        Assert.Equal(2, imported.AppliedCount);
        Assert.Equal(new[] { "imgbbAPIKey", "saveDirectory" }, imported.SkippedKeys);
        Assert.Equal("webp", Defaults.String("imageFormat"));
        Assert.Equal(new byte[] { 1, 2, 3, 4 }, Defaults.Data("beautifyCustomBgImageData"));
        Assert.False(Defaults.Has("downscaleRetina"));
        Assert.Equal("new private key", Defaults.String("imgbbAPIKey"));
        Assert.Equal(@"C:\local", Defaults.String("saveDirectory"));
        Assert.Matches("^winshot-settings-\\d{4}-\\d{2}-\\d{2}\\.json$", SettingsPortability.SuggestedExportFilename());
    }

    [Fact]
    public void OversizedBackgroundIsReportedAndExcluded()
    {
        using var prefs = new ServicesTestDefaults();
        Defaults.Set("beautifyCustomBgImageData", new byte[SettingsPortability.MaxDataValueBytes + 1]);
        var result = SettingsPortability.ExportData();
        Assert.Equal(new[] { "beautifyCustomBgImageData" }, result.SkippedLargeKeys);
        Assert.Null(JsonNode.Parse(result.Data)!["settings"]!["beautifyCustomBgImageData"]);
    }

    [Theory]
    [InlineData("no JSON", SettingsPortability.ErrorKind.NotJSON)]
    [InlineData("{\"type\":\"other\",\"settings\":{}}", SettingsPortability.ErrorKind.WrongFileType)]
    [InlineData("{\"type\":\"macshot-settings\",\"schemaVersion\":2,\"settings\":{}}", SettingsPortability.ErrorKind.NewerSchema)]
    [InlineData("{\"type\":\"macshot-settings\"}", SettingsPortability.ErrorKind.MissingSettings)]
    public void InvalidImportLeavesSettingsUntouched(string json, SettingsPortability.ErrorKind kind)
    {
        using var prefs = new ServicesTestDefaults();
        Defaults.Set("imageFormat", "webp");
        var error = Assert.Throws<SettingsPortability.ImportError>(() => SettingsPortability.ImportData(Encoding.UTF8.GetBytes(json)));
        Assert.Equal(kind, error.Kind);
        Assert.Equal("webp", Defaults.String("imageFormat"));
    }
}
