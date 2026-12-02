namespace Winshot;

public static class VideoCompositionRendering
{
    public static EffectsCompositionInstruction SceneComposition(VideoCompositionBuilder.Result processed,
        VideoSceneSnapshot scene, IEnumerable<VideoCensorSnapshot> censors,
        IEnumerable<EffectsCompositionInstruction.TextSnapshot> texts, double? frameDuration = null) =>
        new(processed, scene, censors, texts, frameDuration ?? processed.Source.FrameDuration);
}
