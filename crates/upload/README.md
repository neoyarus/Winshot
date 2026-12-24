# winshot-upload

Uploads captures to imgbb, Google Drive or S3-compatible storage, and keeps the credentials for it.
It has no UI and starts nothing by itself.
Only `upload`, `test_s3` and `sign_in_to_drive` use the network, so call them only when the user asks.

## Set up

Create one `Uploader` per process and clone it into jobs. Clones share the Google Drive session.

```rust,no_run
use std::sync::Arc;
use winshot_upload::{FileSecretStore, Uploader};

let store = FileSecretStore::new(r"C:\Users\me\AppData\Roaming\Winshot\credentials.json");
let uploader = Uploader::new(Arc::new(store));
```

`FileSecretStore` writes its own JSON file.
To keep credentials in the app's settings file, implement `SecretStore` (`load`, `save`, `remove`) instead.
Values reach the store already encrypted with DPAPI for the current Windows user.

## Upload

`upload` blocks, so run it on a background job.
The progress callback runs on the thread that called `upload`, and never after it returns.

```rust,no_run
use winshot_upload::{CancelToken, Error, Upload, UploadSettings, Uploader};

fn job(uploader: Uploader, settings: UploadSettings, png: Vec<u8>, cancel: CancelToken) {
    let file = Upload::bytes(png, "Screenshot.png", "image/png");
    // For a recording: Upload::file(r"C:\captures\clip.mp4")
    match uploader.upload(&settings, file, &cancel, &mut |fraction| println!("{fraction:.0}")) {
        Ok(uploaded) => println!("{} {:?}", uploaded.link, uploaded.delete_link),
        Err(Error::Cancelled) => {}
        Err(error) => println!("{error}"),
    }
}
```

- `Upload::bytes` takes `Vec<u8>`, `&[u8]` or `Arc<[u8]>`. `Upload::file` picks the name and MIME type from the path.
- A file is copied to `%TEMP%\Winshot\winshot_upload_*.tmp` first, so it may be changed or deleted during the upload.
  Launch cleanup should delete old copies that a crash left behind. `with_temp_dir` changes the folder.
- `check_ready(&settings)` returns `NotSignedIn` or `S3NotConfigured` without using the network. Call it before showing progress.
- `delete_link` is only set for imgbb. The app keeps the upload history.
- `CancelToken::cancel` makes the call return within about 20 ms. If the file had already been sent, it can still appear at the provider.

These files are refused before anything is sent, with `Error::InvalidFile`:

- empty files, and files another program is still writing
- names that are empty, longer than 255 bytes, or contain `/`, `\` or control characters
- invalid MIME types
- for imgbb, anything that is not an image or is larger than 32 MB
- for S3, object names longer than 1024 bytes including the path prefix

A missing or locked file gives `Error::File`.

## Settings

`UploadSettings` holds everything that is not secret: provider, Drive folder and S3 options.
It implements `Serialize` and `Deserialize` with the C# app's `settings.json` names, so it can be read from that file or used with `#[serde(flatten)]`.

```rust,no_run
use winshot_upload::{CancelToken, Credential, UploadSettings, Uploader, preview_path_prefix};

fn settings_page(uploader: &Uploader, settings: &UploadSettings) -> winshot_upload::Result<()> {
    uploader.set_credential(Credential::S3AccessKeyId, "AKIA...")?; // empty removes it
    let _key: Option<String> = uploader.credential(Credential::ImgbbApiKey)?;
    let _today = preview_path_prefix("{year}/{month}/{day}");
    uploader.test_s3(settings, &CancelToken::new()) // blocks; leaves a small file in the bucket
}
```

`Provider::ALL`, `Provider::id` and `Provider::supports_video` help build the provider list.
Leave credentials, the `s3*` settings and the Drive email out of settings exports, as the C# app does.

## Google Drive account

```rust,no_run
use winshot_upload::{CancelToken, Uploader};

fn sign_in(uploader: &Uploader, cancel: &CancelToken) -> winshot_upload::Result<()> {
    // Blocks until the user is done in the browser, for at most five minutes.
    uploader.sign_in_to_drive(cancel, |url| {
        println!("open {url} in the default browser");
        Ok(())
    })?;
    println!("{:?}", uploader.drive_email()); // None if Google did not return it
    Ok(())
}
```

- `is_drive_signed_in` and `drive_email` only read saved values.
- `sign_out_of_drive` deletes the saved sign-in. Running uploads end with `Error::AccountChanged`. So does signing in again.
- `Error::SignInExpired` means Google no longer accepts the sign-in. `is_drive_signed_in` stays true until the user signs out or in again.

## Moving from the C# app

`import_credentials(&settings_json)` copies the saved keys and Google sign-in from the C# app's parsed `settings.json`.
It never replaces a credential that already exists, and it leaves the C# file alone.

## Behavior that differs from the C# app

- Cancelling is possible.
- A missing refresh token on sign-in is an error, instead of keeping the previous account's token.
- Folder lookups also refresh a rejected token, not only the upload itself.
- S3 credentials, endpoint, bucket and public URL ignore surrounding spaces.
- Drive files keep their real MIME type instead of `video/mp4` for everything that is not a GIF.
- S3 and Drive uploads above 1 MB ask the server first (`Expect: 100-continue`), so a refusal shows its reason.

HTTP uses `ureq` with Windows' own TLS and certificates. `reqwest` cannot send S3 object paths that contain `.` or `..` segments as they were signed.
Proxies come from the usual environment variables or from Windows, including automatic configuration scripts. All proxied requests use `CONNECT`.

## Tests

`cargo test -p winshot-upload` uses fake or loopback servers and in-memory or temporary credential stores.
One test runs Windows PowerShell to check the DPAPI format against .NET.
