//! The browsers the app can take the YouTube session from, where each keeps its cookies, and the
//! owner's choice among them.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Browser {
    Chrome,
    Arc,
    Brave,
    Edge,
    Vivaldi,
    Opera,
    Firefox,
    Safari,
}

/// How a browser stores its cookies.
pub(super) enum Store {
    /// A Chromium cookie database, encrypted with a key kept in the Keychain under
    /// `service`/`account`. `dirs` are candidate folders under Application Support.
    Chromium { dirs: &'static [&'static str], service: &'static str, account: &'static str },
    Firefox,
    Safari,
}

impl Browser {
    pub const ALL: [Browser; 8] = [
        Browser::Chrome,
        Browser::Safari,
        Browser::Firefox,
        Browser::Arc,
        Browser::Brave,
        Browser::Edge,
        Browser::Vivaldi,
        Browser::Opera,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Browser::Chrome => "Google Chrome",
            Browser::Arc => "Arc",
            Browser::Brave => "Brave",
            Browser::Edge => "Microsoft Edge",
            Browser::Vivaldi => "Vivaldi",
            Browser::Opera => "Opera",
            Browser::Firefox => "Firefox",
            Browser::Safari => "Safari",
        }
    }

    /// Stable id for the saved choice.
    pub fn id(self) -> &'static str {
        match self {
            Browser::Chrome => "chrome",
            Browser::Arc => "arc",
            Browser::Brave => "brave",
            Browser::Edge => "edge",
            Browser::Vivaldi => "vivaldi",
            Browser::Opera => "opera",
            Browser::Firefox => "firefox",
            Browser::Safari => "safari",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.id() == id.trim())
    }

    fn bundle_id(self) -> &'static str {
        match self {
            Browser::Chrome => "com.google.Chrome",
            Browser::Arc => "company.thebrowser.Browser",
            Browser::Brave => "com.brave.Browser",
            Browser::Edge => "com.microsoft.edgemac",
            Browser::Vivaldi => "com.vivaldi.Vivaldi",
            Browser::Opera => "com.operasoftware.Opera",
            Browser::Firefox => "org.mozilla.firefox",
            Browser::Safari => "com.apple.Safari",
        }
    }

    pub(super) fn store(self) -> Store {
        let chromium = |dirs, service, account| Store::Chromium { dirs, service, account };
        match self {
            Browser::Chrome => chromium(&["Google/Chrome/Default"], "Chrome Safe Storage", "Chrome"),
            Browser::Arc => chromium(&["Arc/User Data/Default"], "Arc Safe Storage", "Arc"),
            Browser::Brave => chromium(&["BraveSoftware/Brave-Browser/Default"], "Brave Safe Storage", "Brave"),
            Browser::Edge => chromium(&["Microsoft Edge/Default"], "Microsoft Edge Safe Storage", "Microsoft Edge"),
            Browser::Vivaldi => chromium(&["Vivaldi/Default"], "Vivaldi Safe Storage", "Vivaldi"),
            Browser::Opera => chromium(&["com.operasoftware.Opera/Default", "com.operasoftware.Opera"], "Opera Safe Storage", "Opera"),
            Browser::Firefox => Store::Firefox,
            Browser::Safari => Store::Safari,
        }
    }

    /// Whether macOS knows the browser's app.
    pub fn installed(self) -> bool {
        use objc2_app_kit::NSWorkspace;
        use objc2_foundation::NSString;
        NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(&NSString::from_str(self.bundle_id())).is_some()
    }
}

pub(super) fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub(super) fn application_support() -> Option<PathBuf> {
    Some(home()?.join("Library/Application Support"))
}

/// The first candidate that exists or cannot even be looked at; else the first one.
pub(super) fn first_present(candidates: Vec<PathBuf>) -> Option<PathBuf> {
    let present = candidates.iter().find(|path| !matches!(std::fs::metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound));
    present.or(candidates.first()).cloned()
}

/// Whether macOS privacy protection refuses to let the app read `path`: the owner then grants Full
/// Disk Access. Opens the file and reads nothing.
pub(super) fn refused(path: &Path) -> bool {
    matches!(std::fs::File::open(path), Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied)
}

/// The saved choice of browser lives next to the app's other data; it is not secret.
fn choice_path() -> Option<PathBuf> {
    Some(application_support()?.join("ytmusic-tray/browser"))
}

pub fn chosen() -> Option<Browser> {
    Browser::from_id(&std::fs::read_to_string(choice_path()?).ok()?)
}

/// Saves the owner's choice, or with `None` forgets it.
pub fn choose(browser: Option<Browser>) {
    let Some(path) = choice_path() else { return };
    let _ = match browser {
        Some(browser) => crate::private_fs::write(&path, browser.id().as_bytes()),
        None => std::fs::remove_file(&path),
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        for browser in Browser::ALL {
            assert_eq!(Browser::from_id(browser.id()), Some(browser));
        }
        assert_eq!(Browser::from_id("safari\n"), Some(Browser::Safari));
        assert_eq!(Browser::from_id("netscape"), None);
    }

    #[test]
    fn a_present_candidate_wins_over_a_missing_one() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        let present = dir.path().join("present");
        std::fs::write(&present, b"").unwrap();
        assert_eq!(first_present(vec![missing.clone(), present.clone()]), Some(present));
        assert_eq!(first_present(vec![missing.clone()]), Some(missing));
    }

    #[test]
    fn only_a_refused_file_counts_as_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("Cookies");
        std::fs::write(&locked, b"").unwrap();
        assert!(!refused(&locked));
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert!(refused(&locked));
        assert!(!refused(&dir.path().join("missing")));
    }
}
