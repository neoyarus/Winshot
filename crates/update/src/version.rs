use semver::Version;

use crate::TAG_PREFIX;

/// Which releases a check considers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// Versions like 1.2.3.
    Stable,
    /// Those, and versions like 1.3.0-beta.1.
    Beta,
}

impl Channel {
    pub(crate) fn includes(self, version: &Version) -> bool {
        self == Self::Beta || version.pre.is_empty()
    }
}

/// A person's check shows a version they skipped again; a scheduled one doesn't.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckOrigin {
    Manual,
    Scheduled,
}

/// Build metadata ("+abc") has no place in a release version: it would make two versions compare unclearly.
pub(crate) fn parse_version(text: &str) -> Option<Version> {
    Version::parse(text)
        .ok()
        .filter(|version| version.build.is_empty())
}

pub(crate) fn parse_tag(tag: &str) -> Option<Version> {
    parse_version(tag.strip_prefix(TAG_PREFIX)?)
}

/// Whether to offer `release` to someone running `installed`.
pub fn should_offer(
    release: &Version,
    installed: &Version,
    skipped: Option<&Version>,
    origin: CheckOrigin,
) -> bool {
    release > installed && (origin == CheckOrigin::Manual || skipped != Some(release))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering::{self, *};

    fn v(text: &str) -> Version {
        parse_version(text).unwrap()
    }

    #[test]
    fn versions_compare_like_semver() {
        let cases: [(&str, &str, Ordering); 5] = [
            ("1.0.1", "1.0.0", Greater),
            ("1.0.0", "1.0.0", Equal),
            ("1.1.0-beta.1", "1.0.9", Greater),
            ("1.1.0-beta.1", "1.1.0", Less),
            ("1.1.0-beta.10", "1.1.0-beta.9", Greater),
        ];
        for (left, right, expected) in cases {
            assert_eq!(v(left).cmp(&v(right)), expected, "{left} {right}");
        }
    }

    #[test]
    fn a_skipped_version_is_offered_only_when_checking_by_hand() {
        use CheckOrigin::*;
        let cases = [
            ("1.0.12", "1.0.11", None, Scheduled, true),
            ("1.0.12", "1.0.11", Some("1.0.12"), Scheduled, false),
            ("1.0.12", "1.0.11", Some("1.0.12"), Manual, true),
            ("1.0.13", "1.0.11", Some("1.0.12"), Scheduled, true),
            ("1.0.11", "1.0.11", None, Manual, false),
            ("1.0.10", "1.0.11", None, Manual, false),
        ];
        for (release, installed, skipped, origin, offered) in cases {
            let skipped = skipped.map(v);
            assert_eq!(
                should_offer(&v(release), &v(installed), skipped.as_ref(), origin),
                offered,
                "{release} {origin:?}"
            );
        }
    }

    #[test]
    fn only_this_editions_tags_are_versions() {
        assert_eq!(parse_tag("rust-v1.2.3-beta.1"), Some(v("1.2.3-beta.1")));
        for tag in [
            "v1.2.3",
            "1.2.3",
            "rust-1.2.3",
            "rust-v1.2",
            "rust-v1.2.3+abc",
            "rust-v01.2.3",
            "Rust-v1.2.3",
            "rust-v1.2.3 ",
        ] {
            assert_eq!(parse_tag(tag), None, "{tag}");
        }
    }
}
