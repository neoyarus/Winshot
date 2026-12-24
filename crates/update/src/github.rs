use semver::Version;
use serde::Deserialize;

use crate::error::{Result, UpdateError};
use crate::transport::Transport;
use crate::updater::Cancel;
use crate::version::{Channel, parse_tag};
use crate::{MANIFEST_NAME, REPOSITORY, download_url, installer_name, release_tag};

const PAGE_SIZE: usize = 100;
const MAX_PAGES: usize = 20;
const MAX_PAGE_BYTES: u64 = 16 << 20;

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: String,
    draft: bool,
    body: Option<String>,
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}

/// A release to offer. Nothing in it is signed: it only says where to look. [`crate::Updater::prepare`] checks the rest.
#[derive(Clone, Debug)]
pub struct Release {
    pub(crate) version: Version,
    pub(crate) notes: String,
    pub(crate) installable: bool,
}

impl Release {
    pub fn version(&self) -> &Version {
        &self.version
    }

    /// The release notes as Markdown.
    pub fn notes(&self) -> &str {
        &self.notes
    }

    /// False when the release has no signed update files; offer [`Self::page_url`] instead.
    pub fn is_installable(&self) -> bool {
        self.installable
    }

    pub fn page_url(&self) -> String {
        page_url(&self.version)
    }
}

fn page_url(version: &Version) -> String {
    format!(
        "https://github.com/{REPOSITORY}/releases/tag/{}",
        release_tag(version)
    )
}

/// The newest published Rust-edition release on `channel`. GitHub's "latest" release is always the WPF edition's, so
/// this goes through the list. The version decides the channel, not GitHub's pre-release mark, which every Rust
/// release carries to stay out of "latest".
pub(crate) fn newest_release(
    transport: &dyn Transport,
    channel: Channel,
) -> Result<Option<Release>> {
    let mut newest: Option<Release> = None;
    for page in 1..=MAX_PAGES {
        let url = format!(
            "https://api.github.com/repos/{REPOSITORY}/releases?per_page={PAGE_SIZE}&page={page}"
        );
        let json = transport.get(&url)?.text(MAX_PAGE_BYTES, &Cancel::new())?;
        let releases: Vec<GitHubRelease> = serde_json::from_str(&json).map_err(|error| {
            UpdateError::Invalid(format!("GitHub's release list couldn't be read: {error}"))
        })?;
        let count = releases.len();
        for release in releases
            .into_iter()
            .filter_map(|release| usable(release, channel))
        {
            if newest
                .as_ref()
                .is_none_or(|best| release.version > best.version)
            {
                newest = Some(release);
            }
        }
        if count < PAGE_SIZE {
            return Ok(newest);
        }
    }
    Err(UpdateError::Invalid(
        "GitHub's release list is too long.".into(),
    ))
}

fn usable(release: GitHubRelease, channel: Channel) -> Option<Release> {
    let version = parse_tag(&release.tag_name)?;
    if release.draft || !channel.includes(&version) || release.html_url != page_url(&version) {
        return None;
    }
    let has = |name: &str| {
        release.assets.iter().any(|asset| {
            asset.name == name && asset.browser_download_url == download_url(&version, name)
        })
    };
    let installable = has(MANIFEST_NAME) && has(&installer_name(&version));
    Some(Release {
        version,
        notes: release.body.unwrap_or_default(),
        installable,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeTransport, github_release, v};
    use serde_json::{Value, json};

    fn newest(releases: Value, channel: Channel) -> Option<Release> {
        newest_release(&FakeTransport::with_releases(releases), channel).unwrap()
    }

    #[test]
    fn channels_come_from_the_version_and_other_editions_are_invisible() {
        let mut draft = github_release("rust-v9.0.0");
        draft["draft"] = json!(true);
        let mut elsewhere = github_release("rust-v8.0.0");
        elsewhere["html_url"] =
            json!("https://github.com/someone/Winshot/releases/tag/rust-v8.0.0");
        let releases = json!([
            github_release("v7.0.0"),
            draft,
            elsewhere,
            github_release("rust-v1.1.0"),
            github_release("rust-v1.2.0-beta.2"),
            github_release("rust-v1.2.0-beta.10"),
            github_release("rust-v1.0.0"),
        ]);
        assert_eq!(
            newest(releases.clone(), Channel::Stable).unwrap().version,
            v("1.1.0")
        );
        assert_eq!(
            newest(releases, Channel::Beta).unwrap().version,
            v("1.2.0-beta.10")
        );
        assert!(
            newest(
                json!([github_release("v7.0.0"), github_release("v7.1.0-beta.1")]),
                Channel::Beta
            )
            .is_none()
        );
        assert!(
            newest(
                json!([github_release("rust-v1.2.0-beta.1")]),
                Channel::Stable
            )
            .is_none()
        );
    }

    #[test]
    fn beta_offers_a_newer_stable_release() {
        let releases = json!([
            github_release("rust-v1.2.0-beta.1"),
            github_release("rust-v1.2.0")
        ]);
        assert_eq!(newest(releases, Channel::Beta).unwrap().version, v("1.2.0"));
    }

    #[test]
    fn a_release_is_installable_only_with_its_own_signed_files() {
        let good = github_release("rust-v1.0.0");
        assert!(
            newest(json!([good]), Channel::Stable)
                .unwrap()
                .is_installable()
        );
        for (index, field, value) in [
            (0, "name", "winshot-update.json"),
            (
                0,
                "browser_download_url",
                "https://example.com/winshot-rust-update.json",
            ),
            (
                0,
                "browser_download_url",
                "https://github.com/neoyarus/Winshot/releases/download/v1.0.0/winshot-rust-update.json",
            ),
            (1, "name", "Winshot-Setup-1.0.0.exe"),
        ] {
            let mut bad = good.clone();
            bad["assets"][index][field] = json!(value);
            assert!(
                !newest(json!([bad]), Channel::Stable)
                    .unwrap()
                    .is_installable(),
                "{value}"
            );
        }
    }

    #[test]
    fn later_pages_are_read_and_a_broken_list_fails() {
        let wpf: Vec<Value> = (0..PAGE_SIZE)
            .map(|i| github_release(&format!("v1.0.{i}")))
            .collect();
        let transport = FakeTransport::with_releases(json!(wpf));
        transport.releases_page(2, json!([github_release("rust-v1.0.0")]));
        assert_eq!(
            newest_release(&transport, Channel::Stable)
                .unwrap()
                .unwrap()
                .version,
            v("1.0.0")
        );

        let missing_page = FakeTransport::with_releases(json!(wpf));
        assert!(newest_release(&missing_page, Channel::Stable).is_err());
        let not_a_list = FakeTransport::with_releases(json!({"message": "rate limited"}));
        assert!(newest_release(&not_a_list, Channel::Stable).is_err());
    }
}
