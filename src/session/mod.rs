//! The YouTube session borrowed from the browser the owner chose. It is read anew at every start and
//! lives only in memory: no `Serialize`, and `Debug` prints cookie names only.

mod browser;
mod chromium;
mod firefox;
mod safari;

pub use browser::{Browser, choose, chosen};

use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::PathBuf;

use sha1::{Digest, Sha1};

pub const ORIGIN: &str = "https://music.youtube.com";

#[derive(Clone)]
pub struct SessionCookie {
    pub domain: String,
    pub path: String,
    pub secure: bool,
    pub expires: Option<u64>,
    pub name: String,
    pub value: String,
}

#[derive(Clone)]
pub struct Session {
    cookies: Vec<SessionCookie>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.cookies.iter().map(|c| c.name.as_str()).collect();
        f.debug_struct("Session").field("cookie_names", &names).finish()
    }
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum SessionError {
    #[error("{}", no_session(.0))]
    NoYoutubeSession(Browser),
    #[error("{}", denied(.0))]
    AccessDenied(Browser),
    /// macOS privacy protection keeps the app out of the browser's data (an app bundle has no
    /// access the terminal had); the owner grants Full Disk Access once.
    #[error("{}", blocked_text(.0))]
    PrivacyBlocked(Browser),
    #[error("{what}: {1}", what = could_not_read(.0))]
    Other(Browser, String),
}

fn no_session(browser: &Browser) -> String {
    let name = browser.name();
    crate::i18n::trf!(
        "У {name} немає входу в YouTube. Увійдіть на music.youtube.com у {name} і спробуйте ще раз.",
        "{name} is not signed in to YouTube. Sign in on music.youtube.com in {name} and try again."
    )
}

fn denied(browser: &Browser) -> String {
    let name = browser.name();
    crate::i18n::trf!(
        "Доступ до cookies {name} заборонено. Спробуйте ще раз і дозвольте доступ у вікні Зв'язки ключів.",
        "Access to {name}'s cookies was denied. Try again and allow it in the Keychain prompt."
    )
}

fn blocked_text(browser: &Browser) -> String {
    let name = browser.name();
    crate::i18n::trf!(
        "Щоб увійти у ваш YouTube, Дзиґа бере з {name} лише cookies YouTube, а macOS дає їх прочитати тільки з повним доступом до диска. Відкрийте налаштування й перетягніть значок нижче в список «Повний доступ до диска». Далі Дзиґа продовжить сама.",
        "To sign in to your YouTube, the app uses only the YouTube cookies from {name}, and macOS lets it read them only with Full Disk Access. Open Settings and drag the icon below into the Full Disk Access list. The app goes on by itself after that."
    )
}

fn could_not_read(browser: &Browser) -> String {
    let name = browser.name();
    crate::i18n::trf!("не вдалося прочитати cookies {name}", "could not read {name}'s cookies")
}

impl Session {
    /// Builds a session; `None` when no SAPISID-type cookie is present, so nobody is signed in.
    pub fn new(cookies: Vec<SessionCookie>) -> Option<Self> {
        let session = Self { cookies: usable_cookies(cookies, now_secs()) };
        session.sapisid().is_some().then_some(session)
    }

    fn sapisid(&self) -> Option<&str> {
        ["SAPISID", "__Secure-3PAPISID"]
            .iter()
            .find_map(|name| self.cookies.iter().find(|c| c.name == *name))
            .map(|c| c.value.as_str())
    }

    /// `Cookie` header value for requests to youtube.com.
    pub fn cookie_header(&self) -> String {
        self.cookies
            .iter()
            .map(|c| format!("{}={}", c.name, c.value))
            .collect::<Vec<_>>()
            .join("; ")
    }

    fn value(&self, name: &str) -> Option<&str> {
        self.cookies.iter().find(|c| c.name == name).map(|c| c.value.as_str())
    }

    /// `Authorization` header value for InnerTube requests at unix time `ts`, in the form current
    /// browsers send: the SAPISID hash plus the 1P/3P variants when those cookies exist.
    pub fn authorization(&self, ts: u64) -> String {
        let sapisid = self.sapisid().expect("checked in Session::new");
        let mut header = sapisidhash(ts, sapisid, ORIGIN);
        for (cookie, label) in [("__Secure-1PAPISID", "SAPISID1PHASH"), ("__Secure-3PAPISID", "SAPISID3PHASH")] {
            if let Some(value) = self.value(cookie) {
                let hash = sapisidhash(ts, value, ORIGIN);
                header.push_str(&format!(" {label} {}", hash.trim_start_matches("SAPISIDHASH ")));
            }
        }
        header
    }

    #[cfg(test)]
    /// Cookie names with domain and value length, for diagnostics. Never the values.
    pub fn describe(&self) -> Vec<String> {
        self.cookies.iter().map(|c| format!("{} @ {} ({} chars)", c.name, c.domain, c.value.len())).collect()
    }

    /// Writes the cookies in Netscape format to a fresh file (mode 0600) in the app's private
    /// cookie folder. The file is deleted when the returned handle is dropped; `remove_cookie_files`
    /// covers quitting and earlier runs that ended without dropping it.
    pub fn netscape_cookie_file(&self) -> std::io::Result<tempfile::NamedTempFile> {
        let mut file = tempfile::Builder::new().prefix(COOKIE_PREFIX).tempfile_in(cookie_dir()?)?;
        file.write_all(netscape_format(&self.cookies).as_bytes())?;
        file.flush()?;
        Ok(file)
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Domains whose cookies a browser sends to music.youtube.com, most specific first.
const SENT_TO_MUSIC: [&str; 4] = ["music.youtube.com", ".music.youtube.com", ".youtube.com", "youtube.com"];

/// Keeps what a browser would send to music.youtube.com: matching domains, not expired, non-empty
/// printable ASCII values, and one cookie per name (the most specific domain wins).
fn usable_cookies(cookies: Vec<SessionCookie>, now: u64) -> Vec<SessionCookie> {
    let mut kept: Vec<SessionCookie> = Vec::new();
    let rank = |domain: &str| SENT_TO_MUSIC.iter().position(|d| *d == domain);
    let mut candidates: Vec<SessionCookie> = cookies
        .into_iter()
        .filter(|c| rank(&c.domain).is_some())
        .filter(|c| c.expires.is_none_or(|e| e == 0 || e > now))
        .filter(|c| !c.value.is_empty() && c.value.bytes().all(|b| (0x21..0x7f).contains(&b) && b != b';'))
        .filter(|c| [&c.name, &c.domain, &c.path].iter().all(|f| !f.is_empty() && f.bytes().all(|b| (0x21..0x7f).contains(&b))))
        .collect();
    candidates.sort_by_key(|c| rank(&c.domain));
    for cookie in candidates {
        if !kept.iter().any(|k| k.name == cookie.name) {
            kept.push(cookie);
        }
    }
    kept
}

pub fn sapisidhash(ts: u64, sapisid: &str, origin: &str) -> String {
    let digest = Sha1::digest(format!("{ts} {sapisid} {origin}").as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("SAPISIDHASH {ts}_{hex}")
}

fn netscape_format(cookies: &[SessionCookie]) -> String {
    let mut out = String::from("# Netscape HTTP Cookie File\n");
    for c in cookies {
        let include_subdomains = if c.domain.starts_with('.') { "TRUE" } else { "FALSE" };
        let secure = if c.secure { "TRUE" } else { "FALSE" };
        let expires = c.expires.unwrap_or(0);
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            c.domain, include_subdomains, c.path, secure, expires, c.name, c.value
        ));
    }
    out
}

const COOKIE_PREFIX: &str = "ytm-cookies-";

/// `$TMPDIR/ytmusic-tray-cookies`, mode 0700, created when missing. Refuses a folder that is a
/// link or belongs to someone else, so cookie files never land where another user can reach them.
fn cookie_dir() -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join("ytmusic-tray-cookies");
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let meta = std::fs::symlink_metadata(&dir)?;
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    if !meta.is_dir() || meta.uid() != uid {
        return Err(std::io::Error::other("the cookie folder is not a private folder of this user"));
    }
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(dir)
}

/// Deletes every cookie file this app may have left: in its own folder and, from versions that
/// wrote straight into `$TMPDIR`, there too. Called at start and on Quit.
pub fn remove_cookie_files() {
    let tmp = std::env::temp_dir();
    remove_cookie_files_in(&[&tmp.join("ytmusic-tray-cookies"), &tmp]);
}

fn remove_cookie_files_in(dirs: &[&std::path::Path]) {
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with(COOKIE_PREFIX) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// Reads the YouTube session of `browser`. Blocking: may show the Keychain prompt.
pub fn from_browser(browser: Browser) -> Result<Session, SessionError> {
    let cookies = match browser.store() {
        browser::Store::Chromium { dirs, service, account } => chromium::read(browser, dirs, service, account)?,
        browser::Store::Firefox => firefox::read()?,
        browser::Store::Safari => safari::read()?,
    };
    Session::new(cookies).ok_or(SessionError::NoYoutubeSession(browser))
}

/// Whether the app still needs Full Disk Access to read `browser`'s cookies. Opens one file and
/// asks the Keychain nothing, so it can be checked every few seconds.
pub fn blocked(browser: Browser) -> bool {
    let path = match browser.store() {
        browser::Store::Chromium { dirs, .. } => chromium::cookie_path(dirs),
        browser::Store::Firefox => firefox::profiles_ini(),
        browser::Store::Safari => safari::cookie_path(),
    };
    path.is_some_and(|path| browser::refused(&path))
}

/// For the live tests: the session of the chosen browser, Chrome when none was chosen.
#[cfg(test)]
pub fn live_session() -> Result<Session, SessionError> {
    from_browser(chosen().unwrap_or(Browser::Chrome))
}

/// Deletes the Keychain item where version 0.1.2 kept a pasted sign-in, if it is there.
pub fn forget_pasted() {
    let _ = security_framework::passwords::delete_generic_password("local.ytmusic-tray", "youtube-session");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(name: &str, value: &str) -> SessionCookie {
        SessionCookie {
            domain: ".youtube.com".into(),
            path: "/".into(),
            secure: true,
            expires: Some(1_900_000_000),
            name: name.into(),
            value: value.into(),
        }
    }

    #[test]
    fn sapisidhash_matches_known_vector() {
        // printf '%s' "1700000000 abcDEF123/xyz https://music.youtube.com" | shasum
        assert_eq!(
            sapisidhash(1_700_000_000, "abcDEF123/xyz", ORIGIN),
            "SAPISIDHASH 1700000000_7a820926189d9e131105ba87b11f5e06d66ba358"
        );
    }

    #[test]
    fn debug_shows_names_not_values() {
        let session = Session::new(vec![cookie("SAPISID", "secret-1"), cookie("SID", "secret-2")]).unwrap();
        let printed = format!("{session:?}");
        assert!(printed.contains("SAPISID") && printed.contains("SID"));
        assert!(!printed.contains("secret-1") && !printed.contains("secret-2"));
    }

    #[test]
    fn session_without_sapisid_is_rejected() {
        assert!(Session::new(vec![cookie("PREF", "x")]).is_none());
    }

    #[test]
    fn falls_back_to_secure_3papisid() {
        let session = Session::new(vec![cookie("__Secure-3PAPISID", "abcDEF123/xyz")]).unwrap();
        let hash = sapisidhash(1_700_000_000, "abcDEF123/xyz", ORIGIN);
        let bare = hash.trim_start_matches("SAPISIDHASH ");
        assert_eq!(session.authorization(1_700_000_000), format!("{hash} SAPISID3PHASH {bare}"));
    }

    #[test]
    fn cookie_file_is_private_netscape_and_removed_on_drop() {
        use std::os::unix::fs::PermissionsExt;
        let session = Session::new(vec![cookie("SAPISID", "v1")]).unwrap();
        let file = session.netscape_cookie_file().unwrap();
        let path = file.path().to_path_buf();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t1900000000\tSAPISID\tv1\n"
        );
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        drop(file);
        assert!(!path.exists());
    }

    #[test]
    fn keeps_one_usable_cookie_per_name() {
        let mut other = cookie("SID", "from-accounts");
        other.domain = "accounts.youtube.com".into();
        let mut specific = cookie("PREF", "music");
        specific.domain = "music.youtube.com".into();
        let mut expired = cookie("OLD", "x");
        expired.expires = Some(10);
        let cookies = vec![
            cookie("SAPISID", "v1"),
            other,
            cookie("PREF", "generic"),
            specific,
            expired,
            cookie("BIN", "bad\u{fffd}value"),
            cookie("EMPTY", ""),
        ];
        let kept = usable_cookies(cookies, 1_000);
        let summary: Vec<(String, String)> = kept.iter().map(|c| (c.name.clone(), c.value.clone())).collect();
        assert_eq!(summary, vec![("PREF".into(), "music".into()), ("SAPISID".into(), "v1".into())]);
    }

    #[test]
    fn authorization_adds_1p_and_3p_hashes_when_present() {
        let session = Session::new(vec![
            cookie("SAPISID", "a"),
            cookie("__Secure-1PAPISID", "b"),
            cookie("__Secure-3PAPISID", "c"),
        ])
        .unwrap();
        let h = |v: &str| sapisidhash(7, v, ORIGIN).trim_start_matches("SAPISIDHASH ").to_string();
        assert_eq!(
            session.authorization(7),
            format!("SAPISIDHASH {} SAPISID1PHASH {} SAPISID3PHASH {}", h("a"), h("b"), h("c"))
        );
    }

    #[test]
    fn cookies_with_control_characters_in_any_field_are_dropped() {
        let cookie = |name: &str, path: &str| SessionCookie {
            domain: ".youtube.com".into(),
            path: path.into(),
            secure: true,
            expires: None,
            name: name.into(),
            value: "v".into(),
        };
        let kept = usable_cookies(vec![cookie("A\tB", "/"), cookie("C", "/\n"), cookie("D", "/")], 1);
        assert_eq!(kept.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), vec!["D"]);
    }

    #[test]
    fn cookie_files_live_in_a_private_folder_and_are_cleaned_up() {
        let session = Session::new(vec![SessionCookie {
            domain: ".youtube.com".into(),
            path: "/".into(),
            secure: true,
            expires: None,
            name: "SAPISID".into(),
            value: "x".into(),
        }])
        .unwrap();
        let file = session.netscape_cookie_file().unwrap();
        let dir = file.path().parent().unwrap().to_path_buf();
        assert!(dir.ends_with("ytmusic-tray-cookies"));
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::metadata(file.path()).unwrap().permissions().mode() & 0o777, 0o600);
        drop(file);
        let other = tempfile::tempdir().unwrap();
        let left = other.path().join(format!("{COOKIE_PREFIX}abc"));
        let unrelated = other.path().join("notes.txt");
        std::fs::write(&left, b"x").unwrap();
        std::fs::write(&unrelated, b"x").unwrap();
        remove_cookie_files_in(&[other.path()]);
        assert!(!left.exists() && unrelated.exists());
    }

    #[test]
    #[ignore = "reads the owner's browser profile; set YTMUSIC_BROWSER (default chrome); run with --ignored"]
    fn live_browser_has_youtube_session() {
        let id = std::env::var("YTMUSIC_BROWSER").unwrap_or_else(|_| "chrome".into());
        let browser = Browser::from_id(&id).expect("a known browser id");
        let session = from_browser(browser).expect("signed-in YouTube session");
        assert!(session.cookie_header().contains("SAPISID"));
    }
}
