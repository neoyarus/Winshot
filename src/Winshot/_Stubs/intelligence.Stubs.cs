namespace Winshot;

// STUB(app)
public sealed partial class AppController
{
    public void ReturnFocusIfNeeded() { }
    public void ReapplySettingsAfterImport() { }
    public void ShowFloatingThumbnail(BitmapSource image, CaptureAnnotationData? annotationData = null, string? historyEntryID = null) { }
    public void RefreshThumbnail(string entryID, BitmapSource image, CaptureAnnotationData? annotationData = null) { }
    public void ShowFailureToast(string message) { }
    public void ShowPin(BitmapSource image, PinSource? source = null) { }
    public void UploadImage(BitmapSource image) { }
    public void RunOCR(BitmapSource image) { }
    public void ConfirmClearHistory() { }
}
