namespace Winshot;

public static class VideoCompositionBuilder
{
    public sealed record Result(PreparedVideoSource Source, IReadOnlyList<VideoSpeeds.Piece> Pieces,
        VideoTimelineMapping TimeMap, double Duration, bool IncludeAudio, string? CameraTrack)
    {
        public int AudioTrackCount => IncludeAudio ? Source.AudioTrackCount : 0;
    }

    public static Result Build(PreparedVideoSource asset, IEnumerable<VideoSpeeds.Piece> pieces,
        bool includeAudio, string? camera = null)
    {
        var normalized = pieces.Where(p => double.IsFinite(p.CompositionDuration) && p.CompositionDuration > 0).ToArray();
        if (asset.PixelSize is null || normalized.Length == 0)
            throw new InvalidOperationException(L("The video could not be prepared for export."));
        var map = new List<EffectsCompositionInstruction.TimeMapEntry>(normalized.Length);
        double cursor = 0;
        foreach (var piece in normalized)
        {
            double next = cursor + piece.CompositionDuration;
            map.Add(new(cursor, next, piece.SrcStart, piece.Factor));
            cursor = next;
        }
        return new(asset, Array.AsReadOnly(normalized), new VideoTimelineMapping(map), cursor,
            includeAudio && asset.AudioTrackCount > 0, camera);
    }
}
