use super::{Settings, widgets::*};
use crate::host::Host;
use anyhow::Result;
use egui::*;
use std::time::{Duration, Instant};
use winshot_resources::tr;
use winshot_upload::{
    Credential, DEFAULT_FOLDER_NAME, Provider, UploadSettings, Uploader, preview_path_prefix,
};

/// Credentials are kept by the uploader, encrypted for this Windows user, and never in the preferences.
#[derive(Default)]
struct Secret {
    value: String,
    saved: String,
}

impl Secret {
    fn load(uploader: &Uploader, credential: Credential) -> Result<Self> {
        let value = uploader.credential(credential)?.unwrap_or_default();
        Ok(Self {
            saved: value.clone(),
            value,
        })
    }

    fn commit(&mut self, uploader: &Uploader, credential: Credential) -> Result<()> {
        if self.value != self.saved {
            uploader.set_credential(credential, &self.value)?;
            self.value = self.value.trim().into();
            self.saved = self.value.clone();
        }
        Ok(())
    }
}

struct Account {
    signed_in: bool,
    email: Option<String>,
    checked: Instant,
}

/// What this tab reads from the uploader. Empty until the tab is first shown.
#[derive(Default)]
pub struct Form {
    secrets: Option<[Secret; 3]>,
    account: Option<Account>,
    incomplete: bool,
}

const SECRETS: [Credential; 3] = [
    Credential::ImgbbApiKey,
    Credential::S3AccessKeyId,
    Credential::S3SecretAccessKey,
];

impl Form {
    fn load(&mut self, uploader: &Uploader) -> Result<()> {
        if self.secrets.is_none() {
            // Set first: an unreadable store is reported once, and typing a new value replaces it.
            self.secrets = Some(Default::default());
            for (secret, credential) in self.secrets.iter_mut().flatten().zip(SECRETS) {
                *secret = Secret::load(uploader, credential)?;
            }
        }
        // Signing in happens in another window.
        if self
            .account
            .as_ref()
            .is_none_or(|a| a.checked.elapsed() > Duration::from_secs(1))
        {
            let signed_in = uploader.is_drive_signed_in();
            let email = if signed_in {
                uploader.drive_email()
            } else {
                None
            };
            self.account = Some(Account {
                signed_in,
                email,
                checked: Instant::now(),
            });
        }
        Ok(())
    }

    /// Saves edited credentials. Called when a field is left, the tab changes and the window closes.
    pub fn commit(&mut self, host: &Host) -> Result<()> {
        for (secret, credential) in self.secrets.iter_mut().flatten().zip(SECRETS) {
            secret.commit(&host.uploader, credential)?;
        }
        Ok(())
    }

    fn secret_row(
        &mut self,
        ui: &mut Ui,
        host: &Host,
        label: &str,
        index: usize,
        placeholder: &str,
    ) -> Result<()> {
        let Some(secret) = self.secrets.as_mut().map(|s| &mut s[index]) else {
            return Ok(());
        };
        let left = row(ui, label, |ui| {
            let edit = field(ui, &mut secret.value, placeholder, 360.).password(true);
            ui.add(edit).lost_focus()
        });
        if left {
            secret.commit(&host.uploader, SECRETS[index])
        } else {
            Ok(())
        }
    }
}

struct Link {
    link: String,
    delete: String,
}

/// Newest first.
fn upload_history(prefs: &crate::preferences::Prefs) -> Vec<Link> {
    let saved = prefs
        .get::<Vec<serde_json::Value>>("imgbbUploads")
        .unwrap_or_default();
    let text =
        |item: &serde_json::Value, key: &str| item[key].as_str().unwrap_or_default().to_owned();
    saved
        .iter()
        .rev()
        .map(|item| Link {
            link: text(item, "link"),
            delete: text(item, "deleteURL"),
        })
        .filter(|item| !item.link.is_empty())
        .collect()
}

impl Settings {
    pub(super) fn uploads(&mut self, ui: &mut Ui, host: &mut Host) -> Result<()> {
        let loaded = self.uploads.load(&host.uploader);
        ui.ctx().request_repaint_after(Duration::from_secs(1));

        section(ui, "Upload Provider");
        let providers = [
            ("imgbb", "imgbb (images only)"),
            ("gdrive", "Google Drive (images + videos)"),
            ("s3", "S3-Compatible (images + videos)"),
        ];
        choice(
            ui,
            &mut host.prefs,
            "Provider:",
            "uploadProvider",
            &providers,
        );
        ui.add_space(-4.);
        let drive = self.google_drive(ui, host);
        let s3 = self.s3(ui, host);

        section(ui, "imgbb");
        let imgbb =
            self.uploads
                .secret_row(ui, host, "API key:", 0, &tr("Leave empty to use default"));
        indented(ui, |ui| {
            hint(
                ui,
                tr(
                    "A shared key is included. Get your own free key at imgbb.com/api if you hit rate limits. Images only (no video support).",
                ),
            )
        });

        let history = self.upload_links(ui, host);
        // Every part is drawn before an error ends the frame, or the window would flicker.
        loaded.and(drive).and(s3).and(imgbb).and(history)
    }

    fn google_drive(&mut self, ui: &mut Ui, host: &mut Host) -> Result<()> {
        section(ui, "Google Drive");
        let signed_in = self.uploads.account.as_ref().is_some_and(|a| a.signed_in);
        let email = self.uploads.account.as_ref().and_then(|a| a.email.clone());
        let mut result = Ok(());
        row(ui, "Account:", |ui| {
            let text = if signed_in {
                email.unwrap_or_else(|| tr("Signed in"))
            } else {
                tr("Not signed in")
            };
            ui.label(RichText::new(text).size(11.).color(if signed_in {
                ui.visuals().text_color()
            } else {
                ui.visuals().weak_text_color()
            }));
        });
        indented(ui, |ui| {
            if ui
                .add_enabled(
                    !host.has(crate::host::Role::Progress),
                    Button::new(tr(if signed_in {
                        "Sign Out"
                    } else {
                        "Sign In with Google"
                    })),
                )
                .clicked()
            {
                if signed_in {
                    result = host.uploader.sign_out_of_drive().map_err(Into::into);
                } else if !host.isolated {
                    host.drive_sign_in();
                }
                self.uploads.account = None;
            }
        });
        text_row(
            ui,
            &mut host.prefs,
            "Folder:",
            "gdriveFolderName",
            "",
            DEFAULT_FOLDER_NAME,
        );
        let note = tr(
            "Files are uploaded to this folder in your Google Drive. Leave empty to use \"macshot\". macshot can only use folders it created itself, so a folder you made in Drive with the same name won't be reused. A new one is created instead. Everything stays private and nothing is shared publicly.",
        );
        // The quoted name is the folder's, which is lowercase.
        indented(ui, |ui| {
            hint(
                ui,
                note.replace("\"Winshot\"", &format!("\"{DEFAULT_FOLDER_NAME}\"")),
            )
        });
        result
    }

    fn s3(&mut self, ui: &mut Ui, host: &mut Host) -> Result<()> {
        section(ui, "S3-Compatible Storage");
        let prefs = &mut host.prefs;
        text_row(
            ui,
            prefs,
            "Endpoint:",
            "s3Endpoint",
            "",
            "https://abc123.r2.cloudflarestorage.com",
        );
        text_row(ui, prefs, "Region:", "s3Region", "auto", "auto");
        text_row(ui, prefs, "Bucket:", "s3Bucket", "", "my-bucket");
        let access = self
            .uploads
            .secret_row(ui, host, "Access Key:", 1, "AKIAIOSFODNN7EXAMPLE");
        let secret = self.uploads.secret_row(
            ui,
            host,
            "Secret Key:",
            2,
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        );
        let prefs = &mut host.prefs;
        text_row(
            ui,
            prefs,
            "Public URL:",
            "s3PublicURLBase",
            "",
            "https://cdn.example.com",
        );
        indented(ui, |ui| {
            hint(
                ui,
                tr(
                    "Base URL for public access. If empty, the S3 endpoint URL is used (may not be publicly accessible).",
                ),
            )
        });
        text_row(
            ui,
            prefs,
            "Path Prefix:",
            "s3PathPrefix",
            "",
            "screenshots/{year}/{month}/{day}/",
        );
        let tokens = "{year}/{month}/{day}";
        indented(ui, |ui| {
            hint(ui, format!("{tokens} → {}", preview_path_prefix(tokens)))
        });
        indented_toggle(
            ui,
            prefs,
            "Make uploads publicly readable",
            "s3PublicRead",
            false,
        );
        indented(ui, |ui| {
            hint(
                ui,
                tr(
                    "Sends the public-read ACL so uploaded files are viewable by anyone with the link. Needed for AWS S3, DigitalOcean Spaces, MinIO and Backblaze B2, which store objects privately by default. Leave off for Cloudflare R2, which has no ACLs and rejects the header.",
                ),
            )
        });
        let mut test = Ok(());
        indented(ui, |ui| {
            if ui
                .add_enabled(
                    !host.has(crate::host::Role::Progress),
                    Button::new(tr("Test Connection")),
                )
                .clicked()
            {
                test = self.uploads.commit(host);
                let settings = UploadSettings {
                    provider: Provider::S3,
                    ..host.upload_settings()
                };
                self.uploads.incomplete =
                    test.is_ok() && host.uploader.check_ready(&settings).is_err();
                if test.is_ok() && !self.uploads.incomplete && !host.isolated {
                    host.test_s3();
                }
            }
            if self.uploads.incomplete {
                let text = tr("Fill in endpoint, bucket, and credentials first");
                ui.label(
                    RichText::new(text)
                        .size(12.)
                        .color(Color32::from_rgb(255, 159, 10)),
                );
            }
            hint(
                ui,
                tr(
                    "Works with AWS S3, Cloudflare R2, MinIO, DigitalOcean Spaces, Backblaze B2, and other S3-compatible services. Supports images and videos.",
                ),
            );
        });
        access.and(secret).and(test)
    }

    fn upload_links(&mut self, ui: &mut Ui, host: &Host) -> Result<()> {
        section(ui, "Upload History");
        let uploads = upload_history(&host.prefs);
        if uploads.is_empty() {
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(tr("No uploads yet.")).size(13.).weak());
            });
        }
        let mut result = Ok(());
        for (index, upload) in uploads.iter().enumerate() {
            ui.push_id(("upload", index), |ui| {
                group(ui, |ui| {
                    for (tag, link) in [("URL", &upload.link), ("DEL", &upload.delete)] {
                        if link.is_empty() {
                            continue;
                        }
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [34., 24.],
                                Label::new(
                                    RichText::new(tag)
                                        .font(super::appearance::emphasis(ui, 10.))
                                        .color(ui.visuals().weak_text_color()),
                                ),
                            );
                            // Deletion links in particular should be selectable without
                            // navigating to them. Copy always takes the complete URL.
                            let text =
                                RichText::new(link)
                                    .monospace()
                                    .size(11.)
                                    .color(if tag == "URL" {
                                        ui.visuals().text_color()
                                    } else {
                                        ui.visuals().weak_text_color()
                                    });
                            let width = (ui.available_width() - 60.).max(48.);
                            ui.allocate_ui_with_layout(
                                vec2(width, 24.),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_width(width);
                                    ui.add(Label::new(text).selectable(true).truncate())
                                        .on_hover_text(link);
                                },
                            );
                            if let Err(error) = self.copy_button(ui, host, "Copy", || link.clone())
                            {
                                result = Err(error);
                            }
                        });
                    }
                });
            });
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preferences::Prefs;
    use std::sync::Arc;
    use winshot_upload::MemorySecretStore;

    #[test]
    fn credentials_are_saved_once_trimmed_and_removed_when_empty() {
        let uploader = Uploader::new(Arc::new(MemorySecretStore::default()));
        let credential = Credential::S3AccessKeyId;
        let mut secret = Secret::load(&uploader, credential).unwrap();
        secret.value = " key ".into();
        secret.commit(&uploader, credential).unwrap();
        assert_eq!(
            uploader.credential(credential).unwrap().as_deref(),
            Some("key")
        );
        assert_eq!(secret.value, "key");
        // Without an edit, a value changed elsewhere is not overwritten.
        uploader.set_credential(credential, "other").unwrap();
        secret.commit(&uploader, credential).unwrap();
        assert_eq!(
            uploader.credential(credential).unwrap().as_deref(),
            Some("other")
        );
        secret.value.clear();
        secret.commit(&uploader, credential).unwrap();
        assert_eq!(uploader.credential(credential).unwrap(), None);
    }

    #[test]
    fn the_newest_upload_comes_first_and_damage_is_skipped() {
        let mut p = Prefs::default();
        p.set("imgbbUploads", serde_json::json!([{"link": "a", "deleteURL": "da"}, 4, {"deleteURL": "x"}, {"link": "b"}]));
        let links = upload_history(&p);
        assert_eq!(
            links.iter().map(|l| l.link.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );
        assert_eq!(
            (links[0].delete.as_str(), links[1].delete.as_str()),
            ("", "da")
        );
    }
}
