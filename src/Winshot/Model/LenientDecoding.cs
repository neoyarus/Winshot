using System.Text.Json.Serialization;

namespace Winshot;

public static class LenientDecoding
{
    public static T Decode<T>(this JsonElement element, string key, T fallback, JsonSerializerOptions? options = null)
    {
        if (element.ValueKind != JsonValueKind.Object || !element.TryGetProperty(key, out var value)
            || value.ValueKind == JsonValueKind.Null)
            return fallback;

        try { return value.Deserialize<T>(options ?? JsonOptions.Lenient) ?? fallback; }
        catch (JsonException) { return fallback; }
    }

    public static T? DecodeOptional<T>(this JsonElement element, string key, JsonSerializerOptions? options = null)
        => element.Decode(key, default(T), options);
}

public static class LenientArrayDecoder
{
    public static List<T>? Decode<T>(byte[] data, bool requireAll = false)
    {
        try
        {
            using var document = JsonDocument.Parse(data, new JsonDocumentOptions
            {
                AllowTrailingCommas = JsonOptions.Lenient.AllowTrailingCommas,
                CommentHandling = JsonOptions.Lenient.ReadCommentHandling
            });
            if (document.RootElement.ValueKind != JsonValueKind.Array)
                return null;

            var result = new List<T>();
            foreach (var item in document.RootElement.EnumerateArray())
            {
                try
                {
                    var value = item.Deserialize<T>(JsonOptions.Lenient);
                    if (value is not null)
                    {
                        result.Add(value);
                        continue;
                    }
                }
                catch (JsonException) { }
                if (requireAll)
                    return null;
            }

            return result.Count > 0 || document.RootElement.GetArrayLength() == 0 ? result : null;
        }
        catch (JsonException) { return null; }
    }
}

// Each persisted object supplies the list of readable fields. Writing uses
// the standard serializer and the explicitly declared wire names.
internal abstract class ModelObjectConverter<T> : JsonConverter<T> where T : class
{
    protected abstract T Decode(JsonElement element, JsonSerializerOptions options);

    public override T Read(ref Utf8JsonReader reader, Type typeToConvert, JsonSerializerOptions options)
    {
        using var document = JsonDocument.ParseValue(ref reader);
        if (document.RootElement.ValueKind != JsonValueKind.Object)
            throw new JsonException("Expected an object.");
        return Decode(document.RootElement, options);
    }

    public override void Write(Utf8JsonWriter writer, T value, JsonSerializerOptions options)
    {
        writer.WriteStartObject();
        foreach (var property in ModelProperties)
        {
            var field = property.GetValue(value);
            if (field is null)
                continue;
            writer.WritePropertyName(property.GetCustomAttributes(typeof(JsonPropertyNameAttribute), false)
                .Cast<JsonPropertyNameAttribute>().Single().Name);
            JsonSerializer.Serialize(writer, field, property.PropertyType, options);
        }
        writer.WriteEndObject();
    }

    private static readonly System.Reflection.PropertyInfo[] ModelProperties = typeof(T).GetProperties()
        .Where(p => p.IsDefined(typeof(JsonPropertyNameAttribute), false)).ToArray();
}
