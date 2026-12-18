//! Reads the YouTube cookies of Safari from its `Cookies.binarycookies` file. Safari keeps them
//! unencrypted, so there is no Keychain prompt; macOS privacy protection guards the file, so the app
//! needs Full Disk Access. Only YouTube cookies are kept.
//!
//! The file: `cook`, a big-endian page count and page sizes, then the pages. A page: `00 00 01 00`,
//! a little-endian cookie count and offsets. A cookie (little-endian): flags at 0x08, offsets of the
//! domain, name, path and value strings at 0x10..0x20, expiry at 0x28 as seconds since 2001 in an
//! f64; the strings end with a zero byte.

use std::io::Read;
use std::path::PathBuf;

use super::browser::{Browser, home, refused};
use super::{SENT_TO_MUSIC, SessionCookie, SessionError};

const BROWSER: Browser = Browser::Safari;
/// Seconds from 1970-01-01 to 2001-01-01.
const MAC_EPOCH_OFFSET: f64 = 978_307_200.0;
const SECURE: u32 = 0x1;
/// Far above any real cookie file; a bigger one is not read.
const MAX_FILE: u64 = 64 * 1024 * 1024;

/// Safari's own container only: the older `~/Library/Cookies` file may belong to another WebKit app
/// and any program can write it.
pub(super) fn cookie_path() -> Option<PathBuf> {
    Some(home()?.join("Library/Containers/com.apple.Safari/Data/Library/Cookies/Cookies.binarycookies"))
}

pub(super) fn read() -> Result<Vec<SessionCookie>, SessionError> {
    let other = |text: String| SessionError::Other(BROWSER, text);
    let path = cookie_path().ok_or_else(|| other(crate::i18n::t("не знайдено домашню папку", "home folder not found").into()))?;
    if refused(&path) {
        return Err(SessionError::PrivacyBlocked(BROWSER));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .and_then(|file| file.take(MAX_FILE).read_to_end(&mut bytes))
        .map_err(|_| other(crate::i18n::t("немає cookies; відкрийте Safari і увійдіть у YouTube", "no cookies; open Safari and sign in to YouTube").into()))?;
    parse(&bytes).ok_or_else(|| other(crate::i18n::t("не вдалося розібрати файл cookies Safari", "could not parse Safari's cookie file").into()))
}

/// The YouTube cookies in the file; `None` when it is not a cookie file or is cut short.
fn parse(bytes: &[u8]) -> Option<Vec<SessionCookie>> {
    if bytes.get(..4)? != b"cook" {
        return None;
    }
    let pages = be_u32(bytes, 4)? as usize;
    let mut offset = 8 + pages.checked_mul(4)?;
    let mut cookies = Vec::new();
    for index in 0..pages {
        let size = be_u32(bytes, 8 + index * 4)? as usize;
        let page = bytes.get(offset..offset.checked_add(size)?)?;
        cookies.extend(parse_page(page)?);
        offset += size;
    }
    Some(cookies)
}

fn parse_page(page: &[u8]) -> Option<Vec<SessionCookie>> {
    if page.get(..4)? != [0, 0, 1, 0] {
        return None;
    }
    let count = le_u32(page, 4)? as usize;
    // Each cookie takes at least its 4-byte offset, so a bigger count is a broken page.
    if count > page.len().saturating_sub(8) / 4 {
        return None;
    }
    let mut cookies = Vec::new();
    for index in 0..count {
        let start = le_u32(page, 8 + index * 4)? as usize;
        let size = le_u32(page, start)? as usize;
        let cookie = page.get(start..start.checked_add(size)?)?;
        if let Some(cookie) = parse_cookie(cookie)? {
            cookies.push(cookie);
        }
    }
    Some(cookies)
}

/// `Some(None)` for a well-formed cookie of another site.
fn parse_cookie(cookie: &[u8]) -> Option<Option<SessionCookie>> {
    let flags = le_u32(cookie, 0x08)?;
    let text = |at: usize| -> Option<String> {
        let start = le_u32(cookie, at)? as usize;
        let rest = cookie.get(start..)?;
        let end = rest.iter().position(|b| *b == 0)?;
        String::from_utf8(rest[..end].to_vec()).ok()
    };
    let domain = text(0x10)?;
    if !SENT_TO_MUSIC.contains(&domain.as_str()) {
        return Some(None);
    }
    let expiry = f64::from_le_bytes(cookie.get(0x28..0x30)?.try_into().ok()?);
    let expires = (expiry > 0.0).then(|| (expiry + MAC_EPOCH_OFFSET) as u64);
    Some(Some(SessionCookie { domain, name: text(0x14)?, path: text(0x18)?, value: text(0x1c)?, secure: flags & SECURE != 0, expires }))
}

fn be_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn le_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(domain: &str, name: &str, value: &str, flags: u32, expiry: f64) -> Vec<u8> {
        let mut strings = Vec::new();
        let mut offsets = Vec::new();
        for text in [domain, name, "/", value] {
            offsets.push(0x38 + strings.len() as u32);
            strings.extend_from_slice(text.as_bytes());
            strings.push(0);
        }
        let mut out = Vec::new();
        out.extend_from_slice(&((0x38 + strings.len()) as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        for offset in offsets {
            out.extend_from_slice(&offset.to_le_bytes());
        }
        out.extend_from_slice(&[0u8; 8]);
        out.extend_from_slice(&expiry.to_le_bytes());
        out.extend_from_slice(&0f64.to_le_bytes());
        out.extend_from_slice(&strings);
        out
    }

    fn file(cookies: &[Vec<u8>]) -> Vec<u8> {
        let mut page = vec![0, 0, 1, 0];
        page.extend_from_slice(&(cookies.len() as u32).to_le_bytes());
        let mut at = 8 + cookies.len() * 4 + 4;
        for cookie in cookies {
            page.extend_from_slice(&(at as u32).to_le_bytes());
            at += cookie.len();
        }
        page.extend_from_slice(&[0, 0, 0, 0]);
        for cookie in cookies {
            page.extend_from_slice(cookie);
        }
        let mut out = b"cook".to_vec();
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(&(page.len() as u32).to_be_bytes());
        out.extend_from_slice(&page);
        out
    }

    #[test]
    fn reads_youtube_cookies_and_skips_other_sites() {
        let bytes = file(&[
            cookie(".youtube.com", "SAPISID", "secret", 1, 900_000_000.0),
            cookie(".google.com", "SID", "other", 1, 900_000_000.0),
            cookie("music.youtube.com", "PREF", "p", 0, 0.0),
        ]);
        let cookies = parse(&bytes).unwrap();
        let summary: Vec<_> = cookies.iter().map(|c| (c.domain.as_str(), c.name.as_str(), c.value.as_str(), c.secure, c.expires)).collect();
        assert_eq!(
            summary,
            vec![(".youtube.com", "SAPISID", "secret", true, Some(1_878_307_200)), ("music.youtube.com", "PREF", "p", false, None)]
        );
    }

    #[test]
    fn a_cut_or_foreign_file_is_rejected() {
        let bytes = file(&[cookie(".youtube.com", "SAPISID", "secret", 1, 1.0)]);
        assert!(parse(&bytes[..bytes.len() - 3]).is_none());
        assert!(parse(b"SQLite format 3\0").is_none());
        assert!(parse(b"").is_none());
    }
}
