# Winshot Privacy Policy

Last updated December 24, 2026.

## Local processing and storage

Winshot is a free, open-source screenshot and screen recording tool for Windows.
Winshot processes OCR, QR codes, background removal, and speech captions on your device.
It sends no telemetry, analytics, or crash reports to the Winshot authors.

Screenshots and recordings are saved to your chosen locations. Winshot stores settings
in `%APPDATA%\Winshot` and local history, projects, and recordings in `%LOCALAPPDATA%\Winshot`.
You can control or disable capture history in Settings.

Editable history and `.winshot` files can contain the original image, including
pixels hidden by annotations or redactions. Check the flattened export before
sharing it. Deleting a history entry leaves separately saved files in place.

If enabled, recording can include system sound, microphone audio, camera
video, pointer positions and icons, clicks and keystrokes. Editable projects may
store pointer data and keystrokes in a separate file and camera video in a separate MP4.
**Show Keystrokes** is off by default. With it enabled, **Shortcuts Only** shows combinations
with Ctrl, Alt or Windows in the live overlay. **All Keystrokes** also shows ordinary typing
and held modifiers. An editable recording with **Show Keystrokes** enabled saves completed
keys for Studio in either mode. Camera preview starts when you request it in recording setup.

**Run as administrator** is optional. A separate Windows helper handles configured
shortcuts and scroll capture in administrator windows. During a recording it can
send Winshot the requested click effects and shortcut labels for the captured area.
The helper communicates locally with Winshot and stops when you disable the option
or quit Winshot. The helper does not save its own input history.

## When Winshot uses the network

### Updates

Winshot checks the GitHub Releases API once a day while it is running if
**Check for updates automatically** is enabled. You can also check manually.
The check requests release metadata from `api.github.com/repos/neoyarus/Winshot/releases`
and checks the Rust release manifest. When you choose to download an update, the release
download comes from GitHub.

When administrator access is enabled, Winshot also needs the signed release
manifest for the installed version. It retrieves that file from GitHub when a
verified copy is missing, even if automatic update checks are off. The request
contains no captures or input events.

### Translation

When you request a translation, Winshot sends the text to translate and the
target language to Google Translate. OCR itself runs locally. Choosing a web
search opens the browser with the selected text as a search query.

### Uploads

Winshot sends captures to a provider only when you request an upload.

- **imgbb** receives the image you choose to upload and the configured API key.
  [imgbb privacy policy](https://imgbb.com/privacy)
- **S3-compatible storage** receives the file, object name, and signed request
  at the endpoint you configure.
- **Google Drive** receives the file and filename you choose to upload.

### Google Drive

Winshot connects directly to Google when you sign in, retrieve the account
email, refresh an access token as needed, or upload a file. Sign-in takes place
on Google's website using OAuth 2.0. Winshot uses these permissions.

- `drive.file` gives Winshot access to the files and folders it creates in your
  Google Drive so it can organize and upload the captures you choose.
- `userinfo.email`, requested as `email`, lets Winshot show which account is
  signed in.

Winshot stores tokens locally, encrypted with Windows Data Protection API
(DPAPI) for your Windows user account. Google Drive files, account data, and
credentials go directly between your device and Google. They are never sent
to the Winshot authors or to any other service.

The Rust edition can import credentials from an existing Winshot installation.
It keeps its encrypted credentials in `%APPDATA%\Winshot\credentials.json`.
Signing out removes the Rust edition's stored Drive credentials. Credentials
in a previous installation can remain there. You can also
revoke Winshot's access from your [Google Account permissions](https://myaccount.google.com/permissions).

Winshot's use and transfer to any other app of information received from Google APIs will adhere to the Google API Services User Data Policy, including the Limited Use requirements.
[Google API Services User Data Policy](https://developers.google.com/terms/api-services-user-data-policy)

## Source and contact

You can inspect how Winshot processes data in the [Winshot source code](https://github.com/neoyarus/Winshot).
For questions about this policy, open a [GitHub issue](https://github.com/neoyarus/Winshot/issues).
