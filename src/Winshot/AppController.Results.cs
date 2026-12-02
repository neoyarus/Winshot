namespace Winshot;

public sealed partial class AppController
{
    private OCRResultController? _ocrController;
#if !OFFLINE
    private UploadToastController? _uploadToastController;
#endif
    private UploadToastController? _errorToastController;

    public void RunOCR(BitmapSource image) =>
        VisionOCR.PerformTextAndQRCodeRecognition(image,
            result => OnMain(() => DeliverOCR(result, image, Defaults.Integer("ocrAction"))));

    private void DeliverOCR(OCRScanResult result, BitmapSource? image, int action)
    {
        if ((action is 0 or 2) && result.CopyText.Length != 0) CopyText(result.CopyText);
        if (action is not (0 or 1)) return;

        var previous = _ocrController;
        var controller = new OCRResultController(result.Text, image, result.QrCodes);
        controller.OnClose = () =>
        {
            if (!ReferenceEquals(_ocrController, controller)) return;
            _ocrController = null;
        };
        _ocrController = controller;
        previous?.Close();
        controller.Show();
    }

    public void ShowFailureToast(string message)
    {
        if (!MainThread.IsMain)
        {
            MainThread.Async(() => ShowFailureToast(message));
            return;
        }
        _errorToastController?.Dismiss();
        var toast = _errorToastController = new UploadToastController();
        toast.OnDismiss = () =>
        {
            if (ReferenceEquals(_errorToastController, toast)) _errorToastController = null;
        };
        toast.Show(message);
        toast.ShowError(message, asUploadFailure: false);
    }

    public void UploadImage(BitmapSource image)
    {
#if !OFFLINE
        _uploadToastController?.Dismiss();
        var toast = _uploadToastController = new UploadToastController();
        toast.OnDismiss = () =>
        {
            if (ReferenceEquals(_uploadToastController, toast)) _uploadToastController = null;
        };
        toast.Show(L("Uploading..."));

        void Finished(string? link, Exception? error, string deleteURL = "", bool track = false) => OnMain(() =>
        {
            if (error is not null)
            {
                if (ReferenceEquals(_uploadToastController, toast)) toast.ShowError(error.Message);
                return;
            }
            if (link is null) return;
            if (track)
            {
                var uploads = Defaults.Decode<List<Dictionary<string, string>>>("imgbbUploads") ?? [];
                uploads.Add(new Dictionary<string, string> { ["link"] = link, ["deleteURL"] = deleteURL });
                Defaults.SetJson("imgbbUploads", uploads);
            }
            if (!ReferenceEquals(_uploadToastController, toast)) return;
            CopyText(link);
            toast.ShowSuccess(link, deleteURL);
        });

        switch (Defaults.String("uploadProvider"))
        {
            case "gdrive":
                if (!GoogleDriveUploader.Shared.IsSignedIn) toast.ShowError(L("Google Drive not signed in"));
                else GoogleDriveUploader.Shared.UploadImage(image, completion: (link, error) => Finished(link, error));
                break;
            case "s3":
                if (!S3Uploader.Shared.IsConfigured) toast.ShowError(L("S3 not configured. Check Settings."));
                else S3Uploader.Shared.UploadImage(image,
                    progress: fraction => OnMain(() =>
                    {
                        if (ReferenceEquals(_uploadToastController, toast)) toast.UpdateProgress(fraction);
                    }),
                    completion: (link, error) => Finished(link, error));
                break;
            default:
                ImageUploader.Upload(image, completion: (result, error) => Finished(result?.Link, error, result?.DeleteURL ?? "", track: true));
                break;
        }
#endif
    }

    private void CopyText(string text)
    {
        try { Clipboard.SetText(text); }
        catch (System.Runtime.InteropServices.ExternalException ex) { ShowFailureToast(ex.Message); }
    }
}
