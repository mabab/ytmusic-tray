//! The latest release on GitHub: its version and where its app archive is.

use std::fmt;

const REPO: &str = "mabab/ytmusic-tray";
/// The API answer is a few kilobytes; an archive is about 10 MB.
pub const MAX_ARCHIVE: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// `1.2.3` or `v1.2.3`; nothing else, so a pre-release tag is never taken for a release.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
        let mut number = || -> Option<u32> {
            let part = parts.next()?;
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            part.parse().ok()
        };
        let version = Version(number()?, number()?, number()?);
        parts.next().is_none().then_some(version)
    }

    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).expect("the package version is X.Y.Z")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: Version,
    pub archive_url: String,
}

impl Release {
    pub fn page_url(&self) -> String {
        format!("https://github.com/{REPO}/releases/tag/v{}", self.version)
    }
}

pub fn latest_url() -> String {
    format!("https://api.github.com/repos/{REPO}/releases/latest")
}

/// The release in a GitHub API answer, if it carries this version's app archive at the address
/// GitHub gives the project's own uploads. An asset pointing anywhere else is not taken.
pub fn parse_release(json: &serde_json::Value) -> Option<Release> {
    let version = Version::parse(json["tag_name"].as_str()?)?;
    let expected = format!("https://github.com/{REPO}/releases/download/v{version}/dzyga-{version}-arm64.zip");
    let assets = json["assets"].as_array()?;
    let found = assets.iter().any(|asset| asset["browser_download_url"].as_str() == Some(expected.as_str()));
    found.then_some(Release { version, archive_url: expected })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer(tag: &str, urls: &[&str]) -> serde_json::Value {
        let assets: Vec<_> = urls.iter().map(|url| json!({ "browser_download_url": url })).collect();
        json!({ "tag_name": tag, "html_url": "https://example.com/", "assets": assets })
    }

    #[test]
    fn versions_compare_by_number() {
        assert_eq!(Version::parse("v0.1.10"), Some(Version(0, 1, 10)));
        assert!(Version(0, 1, 10) > Version(0, 1, 9));
        assert!(Version(1, 0, 0) > Version(0, 99, 99));
        for bad in ["", "v1.2", "1.2.3.4", "1.2.3-beta", "1.-2.3", "v 1.2.3", "1.2.x"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert_eq!(Version::current().to_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn the_archive_is_taken_only_from_the_projects_own_upload() {
        let zip = "https://github.com/mabab/ytmusic-tray/releases/download/v0.1.4/dzyga-0.1.4-arm64.zip";
        let pkg = "https://github.com/mabab/ytmusic-tray/releases/download/v0.1.4/dzyga-0.1.4-arm64.pkg";
        let release = parse_release(&answer("v0.1.4", &[pkg, zip])).unwrap();
        assert_eq!(release.version, Version(0, 1, 4));
        assert_eq!(release.archive_url, zip);
        assert_eq!(release.page_url(), "https://github.com/mabab/ytmusic-tray/releases/tag/v0.1.4");

        assert_eq!(parse_release(&answer("v0.1.4", &[pkg])), None, "no archive");
        let elsewhere = "https://evil.example/mabab/ytmusic-tray/releases/download/v0.1.4/dzyga-0.1.4-arm64.zip";
        assert_eq!(parse_release(&answer("v0.1.4", &[elsewhere])), None);
        let other_version = "https://github.com/mabab/ytmusic-tray/releases/download/v0.1.3/dzyga-0.1.3-arm64.zip";
        assert_eq!(parse_release(&answer("v0.1.4", &[other_version])), None);
        assert_eq!(parse_release(&answer("nightly", &[zip])), None);
        assert_eq!(parse_release(&json!({})), None);
    }
}
