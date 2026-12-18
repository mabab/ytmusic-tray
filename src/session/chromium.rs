//! Reads the YouTube cookies of a Chromium browser's Default profile (Chrome, Arc, Brave, Edge,
//! Vivaldi, Opera) in this process. The browser's "… Safe Storage" password comes from the Keychain
//! through Security.framework, so the Keychain prompt and an "Always Allow" name this app; no
//! helper such as `/usr/bin/security` is ever trusted with it. The database is opened read-only
//! and in place; only YouTube rows are selected.

use std::path::{Path, PathBuf};

use aes::cipher::block_padding::Pkcs7;
use aes::cipher::{BlockDecryptMut, KeyIvInit};
use rusqlite::{Connection, OpenFlags};

use super::browser::{Browser, application_support, first_present, refused};
use super::{SENT_TO_MUSIC, SessionCookie, SessionError};

const SALT: &[u8] = b"saltysalt";
const ITERATIONS: u32 = 1003;
/// Seconds from 1601-01-01 (Chrome's epoch) to 1970-01-01.
const CHROME_EPOCH_OFFSET: u64 = 11_644_473_600;
/// From this database version on, every decrypted value starts with a SHA-256 of its host.
const HOST_HASH_VERSION: i64 = 24;

const ERR_SEC_USER_CANCELED: i32 = -128;
const ERR_SEC_AUTH_FAILED: i32 = -25293;
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;

/// The cookie database among the browser's candidate profile folders.
pub(super) fn cookie_path(dirs: &[&str]) -> Option<PathBuf> {
    let root = application_support()?;
    first_present(dirs.iter().map(|dir| root.join(dir).join("Cookies")).collect())
}

/// Checks disk access before asking the Keychain, so the owner meets one step at a time.
pub(super) fn read(browser: Browser, dirs: &[&str], service: &str, account: &str) -> Result<Vec<SessionCookie>, SessionError> {
    let other = |text: String| SessionError::Other(browser, text);
    let name = browser.name();
    let path = cookie_path(dirs).ok_or_else(|| other(crate::i18n::t("не знайдено домашню папку", "home folder not found").into()))?;
    if refused(&path) {
        return Err(SessionError::PrivacyBlocked(browser));
    }
    if !path.exists() {
        return Err(other(crate::i18n::trf!("немає cookies; відкрийте {name} і увійдіть у YouTube", "no cookies; open {name} and sign in to YouTube")));
    }
    let password = security_framework::passwords::get_generic_password(service, account).map_err(|e| match e.code() {
        ERR_SEC_USER_CANCELED | ERR_SEC_AUTH_FAILED => SessionError::AccessDenied(browser),
        ERR_SEC_ITEM_NOT_FOUND => other(crate::i18n::trf!("у Зв'язці ключів немає ключа {name}; відкрийте {name} хоча б раз", "{name}'s key is not in the Keychain; open {name} at least once")),
        _ => other(e.to_string()),
    })?;
    let key = derive_key(&password);
    let connection = open_read_only(&path).map_err(|e| other(e.to_string()))?;
    read_rows(&connection, &key).map_err(|e| other(e.to_string()))
}

fn derive_key(password: &[u8]) -> [u8; 16] {
    let mut key = [0u8; 16];
    pbkdf2::pbkdf2_hmac::<sha1_v10::Sha1>(password, SALT, ITERATIONS, &mut key);
    key
}

/// `immutable=1` reads the file as it is without taking the browser's lock or writing a journal.
/// The file is another program's, so its schema is not trusted to run anything.
pub(super) fn open_read_only(path: &Path) -> rusqlite::Result<Connection> {
    let uri = format!("file:{}?mode=ro&immutable=1", uri_escape(&path.to_string_lossy()));
    let connection = Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI)?;
    connection.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    connection.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    connection.pragma_update(None, "cell_size_check", true)?;
    Ok(connection)
}

fn uri_escape(path: &str) -> String {
    path.chars()
        .map(|c| match c {
            ' ' => "%20".to_string(),
            '%' => "%25".to_string(),
            '?' => "%3F".to_string(),
            '#' => "%23".to_string(),
            _ => c.to_string(),
        })
        .collect()
}

fn read_rows(connection: &Connection, key: &[u8; 16]) -> rusqlite::Result<Vec<SessionCookie>> {
    let version: i64 = connection
        .query_row("SELECT value FROM meta WHERE key = 'version'", [], |row| row.get::<_, String>(0))
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    // Partitioned cookies, set while YouTube was embedded in another site, are not the profile's
    // own session. Older databases have no partition column.
    let partitioned: bool = connection
        .query_row("SELECT COUNT(*) > 0 FROM pragma_table_info('cookies') WHERE name = 'top_frame_site_key'", [], |row| row.get(0))?;
    let own = if partitioned { " AND top_frame_site_key = ''" } else { "" };
    let mut statement = connection.prepare(&format!(
        "SELECT host_key, path, is_secure, expires_utc, name, value, CAST(encrypted_value AS BLOB) \
         FROM cookies WHERE host_key IN (?1, ?2, ?3, ?4){own}"
    ))?;
    let rows = statement.query_map(SENT_TO_MUSIC, |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, bool>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, Vec<u8>>(6)?,
        ))
    })?;
    let mut cookies = Vec::new();
    for row in rows {
        let (domain, path, secure, expires_utc, name, plain, encrypted) = row?;
        let value = if encrypted.is_empty() { Some(plain) } else { decrypt(&encrypted, key, version) };
        let Some(value) = value else { continue };
        cookies.push(SessionCookie { domain, path, secure, expires: unix_expiry(expires_utc), name, value });
    }
    Ok(cookies)
}

/// `None` for a session cookie (Chrome stores 0).
fn unix_expiry(expires_utc: i64) -> Option<u64> {
    let secs = u64::try_from(expires_utc).ok()? / 1_000_000;
    secs.checked_sub(CHROME_EPOCH_OFFSET).filter(|s| *s > 0)
}

/// `v10`-prefixed AES-128-CBC with an IV of 16 spaces; `None` when it does not decrypt to text.
fn decrypt(encrypted: &[u8], key: &[u8; 16], version: i64) -> Option<String> {
    let body = encrypted.strip_prefix(b"v10")?;
    let mut buffer = body.to_vec();
    let plain = Aes128CbcDec::new(key.into(), &[b' '; 16].into()).decrypt_padded_mut::<Pkcs7>(&mut buffer).ok()?;
    let plain = if version >= HOST_HASH_VERSION { plain.get(32..)? } else { plain };
    String::from_utf8(plain.to_vec()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockEncryptMut;

    fn encrypt(plain: &[u8], key: &[u8; 16]) -> Vec<u8> {
        let mut buffer = vec![0u8; plain.len() + 16];
        buffer[..plain.len()].copy_from_slice(plain);
        let sealed = cbc::Encryptor::<aes::Aes128>::new(key.into(), &[b' '; 16].into())
            .encrypt_padded_mut::<Pkcs7>(&mut buffer, plain.len())
            .unwrap()
            .to_vec();
        [b"v10".as_slice(), &sealed].concat()
    }

    #[test]
    fn decrypts_values_with_and_without_the_host_hash() {
        let key = derive_key(b"password");
        assert_eq!(decrypt(&encrypt(b"abc", &key), &key, 23).as_deref(), Some("abc"));
        let hashed = [[7u8; 32].as_slice(), b"abc"].concat();
        assert_eq!(decrypt(&encrypt(&hashed, &key), &key, 24).as_deref(), Some("abc"));
        assert_eq!(decrypt(&encrypt(b"abc", &derive_key(b"other")), &key, 23), None);
        assert_eq!(decrypt(b"v11xxxxxxxxxxxxxxxx", &key, 23), None);
    }

    #[test]
    fn reads_only_youtube_rows_from_a_cookie_database() {
        let key = derive_key(b"password");
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE meta (key TEXT, value TEXT); INSERT INTO meta VALUES ('version', '24');
                 CREATE TABLE cookies (host_key TEXT, path TEXT, is_secure INTEGER, expires_utc INTEGER,
                   name TEXT, value TEXT, encrypted_value BLOB);",
            )
            .unwrap();
        let hashed = [[0u8; 32].as_slice(), b"secret"].concat();
        let insert = "INSERT INTO cookies VALUES (?1, '/', 1, ?2, ?3, '', ?4)";
        connection.execute(insert, rusqlite::params![".youtube.com", 13_400_000_000_000_000i64, "SAPISID", encrypt(&hashed, &key)]).unwrap();
        connection.execute(insert, rusqlite::params![".google.com", 0, "SID", encrypt(&hashed, &key)]).unwrap();
        let cookies = read_rows(&connection, &key).unwrap();
        assert_eq!(cookies.len(), 1);
        assert_eq!((cookies[0].name.as_str(), cookies[0].value.as_str()), ("SAPISID", "secret"));
        assert_eq!(cookies[0].expires, Some(13_400_000_000 - CHROME_EPOCH_OFFSET));
    }

    #[test]
    fn partitioned_cookies_are_left_out() {
        let key = derive_key(b"password");
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE meta (key TEXT, value TEXT); INSERT INTO meta VALUES ('version', '23');
                 CREATE TABLE cookies (host_key TEXT, top_frame_site_key TEXT, path TEXT, is_secure INTEGER,
                   expires_utc INTEGER, name TEXT, value TEXT, encrypted_value BLOB);",
            )
            .unwrap();
        let insert = "INSERT INTO cookies VALUES ('.youtube.com', ?1, '/', 1, 0, 'SAPISID', '', ?2)";
        connection.execute(insert, rusqlite::params!["", encrypt(b"own", &key)]).unwrap();
        connection.execute(insert, rusqlite::params!["https://example.com", encrypt(b"embedded", &key)]).unwrap();
        let values: Vec<String> = read_rows(&connection, &key).unwrap().into_iter().map(|c| c.value).collect();
        assert_eq!(values, vec!["own"]);
    }

    #[test]
    fn session_cookies_have_no_expiry_and_paths_are_escaped() {
        assert_eq!(unix_expiry(0), None);
        assert_eq!(uri_escape("/a b/c?d#e%f"), "/a%20b/c%3Fd%23e%25f");
    }
}
