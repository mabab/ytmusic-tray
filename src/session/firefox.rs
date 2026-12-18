//! Reads the YouTube cookies of Firefox's default profile. Firefox keeps them unencrypted in
//! `cookies.sqlite`, so there is no Keychain prompt. The database is opened read-only and in place;
//! only YouTube rows are selected. Changes Firefox has not yet merged into the main file are not
//! seen, so a sign-in made a moment ago may show up only after Firefox is closed.

use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::browser::{Browser, application_support, refused};
use super::chromium::open_read_only;
use super::{SENT_TO_MUSIC, SessionCookie, SessionError};

const BROWSER: Browser = Browser::Firefox;

fn root() -> Option<PathBuf> {
    Some(application_support()?.join("Firefox"))
}

/// The file that says where the default profile is; macOS privacy protection guards it too.
pub(super) fn profiles_ini() -> Option<PathBuf> {
    Some(root()?.join("profiles.ini"))
}

pub(super) fn read() -> Result<Vec<SessionCookie>, SessionError> {
    let other = |text: &str| SessionError::Other(BROWSER, text.into());
    let not_found = || other(crate::i18n::t("не знайдено профіль Firefox; відкрийте Firefox і увійдіть у YouTube", "no Firefox profile found; open Firefox and sign in to YouTube"));
    let (root, ini) = root().zip(profiles_ini()).ok_or_else(not_found)?;
    if refused(&ini) {
        return Err(SessionError::PrivacyBlocked(BROWSER));
    }
    let text = std::fs::read_to_string(&ini).map_err(|_| not_found())?;
    let profile = default_profile(&text).ok_or_else(not_found)?;
    let path = root.join(profile).join("cookies.sqlite");
    if refused(&path) {
        return Err(SessionError::PrivacyBlocked(BROWSER));
    }
    if !path.exists() {
        return Err(not_found());
    }
    let connection = open_read_only(&path).map_err(|e| SessionError::Other(BROWSER, e.to_string()))?;
    read_rows(&connection).map_err(|e| SessionError::Other(BROWSER, e.to_string()))
}

/// The profile folder, relative to Firefox's folder: the one the installed Firefox uses
/// (`[Install…] Default=`), else the profile marked `Default=1`, else the first one.
fn default_profile(ini: &str) -> Option<String> {
    let mut sections: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for line in ini.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections.push((name.to_string(), Vec::new()));
        } else if let (Some((key, value)), Some(section)) = (line.split_once('='), sections.last_mut()) {
            section.1.push((key.trim().to_string(), value.trim().to_string()));
        }
    }
    let get = |entries: &[(String, String)], key: &str| entries.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let install = sections.iter().filter(|(name, _)| name.starts_with("Install")).find_map(|(_, e)| get(e, "Default"));
    let profiles: Vec<_> = sections.iter().filter(|(name, _)| name.starts_with("Profile")).collect();
    let marked = profiles.iter().find(|(_, e)| get(e, "Default").as_deref() == Some("1")).and_then(|(_, e)| get(e, "Path"));
    let first = profiles.iter().find_map(|(_, e)| get(e, "Path"));
    install.or(marked).or(first).filter(|path| is_inside(path))
}

/// A profile path from the file stays inside Firefox's folder.
fn is_inside(path: &str) -> bool {
    !path.is_empty() && !Path::new(path).is_absolute() && !path.split('/').any(|part| part == "..")
}

fn read_rows(connection: &Connection) -> rusqlite::Result<Vec<SessionCookie>> {
    let mut statement = connection.prepare(
        // Only the profile's own cookies: not those of containers or of partitions under other sites.
        "SELECT host, path, isSecure, expiry, name, value FROM moz_cookies \
         WHERE host IN (?1, ?2, ?3, ?4) AND originAttributes = ''",
    )?;
    let rows = statement.query_map(SENT_TO_MUSIC, |row| {
        Ok(SessionCookie {
            domain: row.get(0)?,
            path: row.get(1)?,
            secure: row.get(2)?,
            expires: unix_expiry(row.get(3)?),
            name: row.get(4)?,
            value: row.get(5)?,
        })
    })?;
    rows.collect()
}

/// Firefox stores seconds since 1970, or milliseconds in newer versions; `None` for a session
/// cookie.
fn unix_expiry(expiry: i64) -> Option<u64> {
    let expiry = u64::try_from(expiry).ok().filter(|e| *e > 0)?;
    Some(if expiry > 100_000_000_000 { expiry / 1000 } else { expiry })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installed_firefox_profile_wins() {
        let ini = "[Profile1]\nName=default\nIsRelative=1\nPath=Profiles/old.default\nDefault=1\n\n\
                   [Profile0]\nName=default-release\nIsRelative=1\nPath=Profiles/new.default-release\n\n\
                   [Install2656FF1E876E9973]\nDefault=Profiles/new.default-release\nLocked=1\n";
        assert_eq!(default_profile(ini).as_deref(), Some("Profiles/new.default-release"));
    }

    #[test]
    fn without_an_install_section_the_default_profile_is_used() {
        let ini = "[General]\nStartWithLastProfile=1\n[Profile0]\nPath=Profiles/a\n[Profile1]\nPath=Profiles/b\nDefault=1\n";
        assert_eq!(default_profile(ini).as_deref(), Some("Profiles/b"));
        assert_eq!(default_profile("[Profile0]\nPath=Profiles/a\n").as_deref(), Some("Profiles/a"));
        assert_eq!(default_profile("[General]\n"), None);
    }

    #[test]
    fn a_profile_outside_firefox_folder_is_ignored() {
        assert_eq!(default_profile("[Profile0]\nPath=/Users/x/elsewhere\nDefault=1\n"), None);
        assert_eq!(default_profile("[Profile0]\nPath=../../x\nDefault=1\n"), None);
    }

    #[test]
    fn reads_only_youtube_rows() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE moz_cookies (host TEXT, path TEXT, isSecure INTEGER, expiry INTEGER, name TEXT, value TEXT,
                   originAttributes TEXT NOT NULL DEFAULT '');
                 INSERT INTO moz_cookies VALUES ('.youtube.com', '/', 1, 1900000000, 'SAPISID', 'secret', '');
                 INSERT INTO moz_cookies VALUES ('.youtube.com', '/', 1, 1900000000, 'SAPISID', 'work', '^userContextId=2');
                 INSERT INTO moz_cookies VALUES ('.google.com', '/', 1, 1900000000, 'SID', 'other', '');
                 INSERT INTO moz_cookies VALUES ('music.youtube.com', '/', 1, 1900000000000, 'PREF', 'p', '');",
            )
            .unwrap();
        let cookies = read_rows(&connection).unwrap();
        let summary: Vec<_> = cookies.iter().map(|c| (c.name.as_str(), c.value.as_str(), c.expires)).collect();
        assert_eq!(summary, vec![("SAPISID", "secret", Some(1_900_000_000)), ("PREF", "p", Some(1_900_000_000))]);
    }
}
