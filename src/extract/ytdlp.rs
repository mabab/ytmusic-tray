use std::ffi::OsString;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::session::Session;
use super::spawn;
use crate::shell::tools;

/// Premium Opus 256k, Opus ~160k, AAC 256k, AAC 128k (spec: Best available audio quality).
pub const FORMAT: &str = "774/251/141/140";
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq)]
pub struct StreamLink {
    pub video_id: String,
    pub url: String,
    pub format_id: String,
    pub duration: Option<Duration>,
    pub expires_at: SystemTime,
    pub headers: Vec<(String, String)>,
    /// When yt-dlp handed the link over. A fresh link answers 403 for its first ~3 s.
    pub obtained_at: SystemTime,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ExtractError {
    #[error("yt-dlp is not installed")]
    NotInstalled,
    #[error("yt-dlp timed out")]
    Timeout,
    #[error("yt-dlp failed: {0}")]
    Failed(String),
    #[error("could not read yt-dlp output: {0}")]
    Parse(String),
}

/// Process ids of running yt-dlp extractions, so Quit can stop them before it exits.
static RUNNING: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Removes its process id from `RUNNING` however the extraction ends.
struct Running(u32);

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.lock().unwrap().retain(|pid| *pid != self.0);
    }
}

/// Kills every running extraction. Quit calls this before exiting, because `std::process::exit`
/// runs no destructors and an orphaned yt-dlp would write the cookie jar back after we left.
pub fn stop_all() {
    for pid in RUNNING.lock().unwrap().drain(..) {
        if let Ok(pid) = i32::try_from(pid) {
            // SAFETY: kill only sends a signal; a pid that already ended makes it fail harmlessly.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
}

/// YouTube video ids are 11 characters of `A-Z a-z 0-9 - _`.
pub fn is_video_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Headers of a stream link worth sending on: the client identity and content negotiation.
fn forwarded(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "user-agent" || name.starts_with("accept") || name.starts_with("sec-fetch")
}

/// Reads the `-J` output of yt-dlp for a single selected format.
pub fn parse_output(json: &Value) -> Result<StreamLink, ExtractError> {
    let field = |name: &str| {
        json[name].as_str().map(str::to_string).ok_or_else(|| ExtractError::Parse(format!("missing {name}")))
    };
    let url = field("url")?;
    let parsed = reqwest::Url::parse(&url).map_err(|e| ExtractError::Parse(e.to_string()))?;
    let on_googlevideo = parsed.host_str().is_some_and(|h| h.ends_with(".googlevideo.com"));
    if parsed.scheme() != "https" || !on_googlevideo {
        return Err(ExtractError::Parse("stream link is not an https googlevideo.com address".into()));
    }
    let expire = parsed
        .query_pairs()
        .find(|(k, _)| k == "expire")
        .and_then(|(_, v)| v.parse::<u64>().ok())
        .ok_or_else(|| ExtractError::Parse("stream link has no expire parameter".into()))?;
    let headers = json["http_headers"]
        .as_object()
        .map(|h| {
            h.iter()
                .filter(|(k, _)| forwarded(k))
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    Ok(StreamLink {
        video_id: field("id")?,
        url,
        format_id: field("format_id")?,
        duration: json["duration"].as_f64().map(Duration::from_secs_f64),
        expires_at: UNIX_EPOCH + Duration::from_secs(expire),
        headers,
        obtained_at: SystemTime::now(),
    })
}

/// Runs yt-dlp as a subprocess of its own, outside the app's privacy grants. The session's cookies
/// go through a private temporary file that lives only while the process runs.
#[derive(Clone, Default)]
pub struct YtDlp;

impl YtDlp {
    pub async fn stream_link(&self, video_id: &str, session: Option<&Session>) -> Result<StreamLink, ExtractError> {
        if !is_video_id(video_id) {
            return Err(ExtractError::Failed("invalid video id".into()));
        }
        let path = tools::subprocess_path();
        if tools::find_in_path("yt-dlp", &path).is_none() {
            return Err(ExtractError::NotInstalled);
        }
        let program = tools::trusted_tool("yt-dlp", &path).map_err(ExtractError::Failed)?;
        let cookie_file = match session {
            Some(s) => Some(s.netscape_cookie_file().map_err(|e| ExtractError::Failed(e.to_string()))?),
            None => None,
        };
        // A clean environment and no user config or plugins: they would see the cookies.
        let mut env: Vec<(OsString, OsString)> = vec![("PATH".into(), path.into())];
        for name in ["HOME", "TMPDIR", "LANG", "LC_ALL", "LC_CTYPE"] {
            if let Some(value) = std::env::var_os(name) {
                env.push((name.into(), value));
            }
        }
        let mut args: Vec<OsString> =
            ["-J", "--no-playlist", "--no-warnings", "--ignore-config", "--no-plugin-dirs", "-f", FORMAT].map(OsString::from).into();
        if let Some(file) = &cookie_file {
            args.push("--cookies".into());
            args.push(file.path().into());
        }
        args.push(format!("https://music.youtube.com/watch?v={video_id}").into());

        let child = spawn::spawn(&program, &args, &env).map_err(|e| ExtractError::Failed(e.to_string()))?;
        RUNNING.lock().unwrap().push(child.pid());
        let _running = Running(child.pid());
        // A timeout or a dropped extraction kills yt-dlp before its cookie file goes.
        let _kill = child.kill_on_drop();
        let output = tokio::time::timeout(TIMEOUT, tokio::task::spawn_blocking(move || child.wait_with_output()))
            .await
            .map_err(|_| ExtractError::Timeout)?
            .map_err(|e| ExtractError::Failed(e.to_string()))?
            .map_err(|e| ExtractError::Failed(e.to_string()))?;
        drop(cookie_file);
        if !output.success {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let last = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("unknown error");
            return Err(ExtractError::Failed(last.to_string()));
        }
        let json: Value = serde_json::from_slice(&output.stdout).map_err(|e| ExtractError::Parse(e.to_string()))?;
        parse_output(&json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Value {
        let path = format!("{}/tests/fixtures/ytdlp_251.json", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn parses_link_format_duration_and_expiry() {
        let link = parse_output(&fixture()).unwrap();
        assert_eq!(link.video_id, "dQw4w9WgXcQ");
        assert_eq!(link.format_id, "251");
        assert_eq!(link.duration, Some(Duration::from_secs(213)));
        assert_eq!(link.expires_at, UNIX_EPOCH + Duration::from_secs(1_797_451_742));
        assert!(link.headers.iter().any(|(k, _)| k == "User-Agent"));
    }

    #[test]
    fn link_without_expire_is_rejected() {
        let mut json = fixture();
        json["url"] = "https://rr1---sn-x.googlevideo.com/videoplayback?itag=251".into();
        assert!(matches!(parse_output(&json), Err(ExtractError::Parse(_))));
    }

    #[test]
    fn links_off_googlevideo_or_without_https_are_rejected() {
        for url in ["https://example.com/a?expire=1", "http://rr1---sn-x.googlevideo.com/a?expire=1", "https://googlevideo.com.evil.io/a?expire=1"] {
            let mut json = fixture();
            json["url"] = url.into();
            assert!(matches!(parse_output(&json), Err(ExtractError::Parse(_))), "{url}");
        }
    }

    #[test]
    fn only_identity_and_negotiation_headers_are_forwarded() {
        let mut json = fixture();
        json["http_headers"] = serde_json::json!({"User-Agent": "a", "Accept-Language": "b", "Sec-Fetch-Mode": "c", "Cookie": "d", "X-Other": "e"});
        let mut names: Vec<String> = parse_output(&json).unwrap().headers.into_iter().map(|(k, _)| k).collect();
        names.sort();
        assert_eq!(names, vec!["Accept-Language", "Sec-Fetch-Mode", "User-Agent"]);
    }

    #[test]
    fn video_ids_are_checked_before_they_reach_yt_dlp() {
        assert!(is_video_id("dQw4w9WgXcQ"));
        for bad in ["-oX", "dQw4w9WgXc", "dQw4w9WgXcQQ", "dQw4w9WgX&Q", "dQw4w9 gXcQ"] {
            assert!(!is_video_id(bad), "{bad}");
        }
    }

    #[tokio::test]
    #[ignore = "uses yt-dlp and the network; run with --ignored"]
    async fn live_link_without_a_session() {
        let link = YtDlp.stream_link("dQw4w9WgXcQ", None).await.unwrap();
        assert!(link.url.starts_with("https://"));
    }

    #[tokio::test]
    #[ignore = "uses the owner's browser session and the network; run with --ignored"]
    async fn live_link_uses_a_preferred_format() {
        let session = tokio::task::spawn_blocking(crate::session::live_session).await.unwrap().unwrap();
        let link = YtDlp.stream_link("dQw4w9WgXcQ", Some(&session)).await.unwrap();
        assert!(["774", "251", "141", "140"].contains(&link.format_id.as_str()), "{}", link.format_id);
    }
}
