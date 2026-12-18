//! InnerTube HTTP client for music.youtube.com.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use super::models::{Page, Playlist, Shelf, Track, YtmError};
use super::parse;
use crate::session::{ORIGIN, Session};

const API: &str = "https://music.youtube.com/youtubei/v1";
const CLIENT_VERSION: &str = "1.20261210.01.00";
const USER_AGENT: &str =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";
/// ytmusicapi's "songs" search filter.
const SONGS_FILTER: &str = "EgWKAQIIAWoMEA4QChADEAQQCRAF";
pub const LIKED_SONGS: &str = "VLLM";
/// Track lists and search are read in English: their bylines are split by English words
/// ("Song", "plays", "1 hr 29 min").
const PARSED_LANGUAGE: &str = "en";
/// Library and home are read in the interface language: their texts are only shown, never parsed.
fn shown_language() -> &'static str {
    crate::i18n::t("uk", "en")
}
/// Home feed pages read for recommended playlists; "Mixed for you" was on the third page.
const HOME_PAGES: usize = 4;

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
}

impl Client {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .expect("HTTP client");
        Self { http }
    }

    async fn post(&self, endpoint: &str, body: Value, session: &Session) -> Result<Value, YtmError> {
        self.post_in(PARSED_LANGUAGE, endpoint, body, session).await
    }

    /// `hl` is the language of YouTube's own texts in the answer.
    async fn post_in(&self, hl: &str, endpoint: &str, mut body: Value, session: &Session) -> Result<Value, YtmError> {
        body["context"] = json!({
            "client": {"clientName": "WEB_REMIX", "clientVersion": CLIENT_VERSION, "hl": hl},
            "user": {}
        });
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let response = self
            .http
            .post(format!("{API}/{endpoint}?prettyPrint=false"))
            .header("Origin", ORIGIN)
            .header("X-Origin", ORIGIN)
            .header("X-Goog-AuthUser", "0")
            .header("Cookie", session.cookie_header())
            .header("Authorization", session.authorization(ts))
            .json(&body)
            .send()
            .await
            .map_err(|e| YtmError::Network(e.without_url().to_string()))?;
        let status = response.status().as_u16();
        if status == 401 || status == 403 {
            return Err(YtmError::SignedOut);
        }
        if !response.status().is_success() {
            let body: Value = response.json().await.unwrap_or_default();
            let message = body["error"]["message"].as_str().unwrap_or("no details").to_string();
            return Err(YtmError::Http(status, message));
        }
        let value: Value = response.json().await.map_err(|e| YtmError::Parse(e.without_url().to_string()))?;
        if parse::signed_out(&value) {
            return Err(YtmError::SignedOut);
        }
        Ok(value)
    }

    pub async fn library_playlists(&self, session: &Session) -> Result<Vec<Playlist>, YtmError> {
        let response = self.post_in(shown_language(), "browse", json!({"browseId": "FEmusic_liked_playlists"}), session).await?;
        parse::library_playlists(&response)
    }

    /// Likes the song on the account, or with `liked == false` removes the like.
    pub async fn set_liked(&self, video_id: &str, liked: bool, session: &Session) -> Result<(), YtmError> {
        let endpoint = if liked { "like/like" } else { "like/removelike" };
        self.post(endpoint, json!({"target": {"videoId": video_id}}), session).await.map(|_| ())
    }

    /// The playlist shelves of the home feed, from its first `HOME_PAGES` pages.
    pub async fn home_shelves(&self, session: &Session) -> Result<Vec<Shelf>, YtmError> {
        let mut shelves = Vec::new();
        let mut body = json!({"browseId": "FEmusic_home"});
        for _ in 0..HOME_PAGES {
            let page = parse::home_shelves(&self.post_in(shown_language(), "browse", body, session).await?)?;
            shelves.extend(page.items);
            let Some(token) = page.continuation else { break };
            body = json!({"continuation": token});
        }
        Ok(shelves)
    }

    /// First page when `continuation` is `None`; `id` is a browse id such as `VLPL...` or `VLLM`.
    pub async fn playlist(&self, id: &str, continuation: Option<&str>, session: &Session) -> Result<Page<Track>, YtmError> {
        let body = match continuation {
            Some(token) => json!({"continuation": token}),
            None => json!({"browseId": id}),
        };
        parse::tracks_page(&self.post("browse", body, session).await?)
    }

    pub async fn search_songs(&self, query: &str, session: &Session) -> Result<Vec<Track>, YtmError> {
        let body = json!({"query": query, "params": SONGS_FILTER});
        parse::search_songs(&self.post("search", body, session).await?)
    }

    pub async fn radio(&self, video_id: &str, session: &Session) -> Result<Vec<Track>, YtmError> {
        let body = json!({"videoId": video_id, "playlistId": format!("RDAMVM{video_id}"), "isAudioOnly": true});
        parse::radio(&self.post("next", body, session).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count_items(node: &Value, out: &mut std::collections::BTreeMap<String, usize>, continuation: &mut bool) {
        match node {
            Value::Object(map) => {
                for (key, value) in map {
                    if key == "continuations" || key == "continuationCommand" {
                        *continuation = true;
                    }
                    if key == "musicTwoRowItemRenderer" || key == "musicResponsiveListItemRenderer" {
                        let id = value["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str().unwrap_or("-");
                        let kind = ["VLLM", "VLSE", "VLRDCLAK", "VLPL", "VLOLAK", "VL", "MPRE", "UC", "FE"]
                            .into_iter()
                            .find(|p| id.starts_with(p))
                            .unwrap_or("other");
                        *out.entry(format!("{key}:{kind}")).or_default() += 1;
                    }
                    count_items(value, out, continuation);
                }
            }
            Value::Array(items) => items.iter().for_each(|v| count_items(v, out, continuation)),
            _ => {}
        }
    }

    /// Where the owner's playlists are: counts per library page and the number of channels on the
    /// account. Prints counts and id kinds only, no titles.
    #[tokio::test]
    #[ignore = "uses the owner's browser session; prints counts only"]
    async fn live_diagnose_library_sources() {
        let session = tokio::task::spawn_blocking(crate::session::live_session).await.unwrap().unwrap();
        let client = Client::new();
        for browse in ["FEmusic_liked_playlists", "FEmusic_library_landing", "FEmusic_library_privately_owned_landing", "FEmusic_library_corpus_artists"] {
            match client.post("browse", json!({"browseId": browse}), &session).await {
                Ok(response) => {
                    let (mut counts, mut more) = (Default::default(), false);
                    count_items(&response, &mut counts, &mut more);
                    println!("{browse}: {counts:?} continuation={more}");
                }
                Err(error) => println!("{browse}: error {error}"),
            }
        }
        match client.post("account/accounts_list", json!({}), &session).await {
            Ok(response) => {
                let text = response.to_string();
                println!(
                    "accounts_list: accountItem={} selected={} hasChannel={}",
                    text.matches("\"accountItem\"").count(),
                    text.matches("\"isSelected\":true").count(),
                    text.matches("\"hasChannel\":true").count()
                );
            }
            Err(error) => println!("accounts_list: error {error}"),
        }
    }

    fn endpoint_kind(item: &Value) -> String {
        let nav = &item["navigationEndpoint"];
        let id = nav["browseEndpoint"]["browseId"]
            .as_str()
            .or(nav["watchPlaylistEndpoint"]["playlistId"].as_str())
            .or(nav["watchEndpoint"]["playlistId"].as_str())
            .or(nav["watchEndpoint"]["videoId"].as_str().map(|_| "video"))
            .unwrap_or("-");
        let how = if nav.get("browseEndpoint").is_some() {
            "browse"
        } else if nav.get("watchPlaylistEndpoint").is_some() {
            "watchPlaylist"
        } else if nav.get("watchEndpoint").is_some() {
            "watch"
        } else {
            "none"
        };
        let prefix = ["VLRDTMAK", "VLRDCLAK", "VLRDAMPL", "VLRD", "VLPL", "VL", "RDTMAK", "RDCLAK", "RDAMPL", "RD", "PL", "MPRE", "UC", "video"]
            .into_iter()
            .find(|p| id.starts_with(p))
            .unwrap_or("other");
        format!("{how}:{prefix}")
    }

    /// Shelves of the home page: item counts and id kinds per shelf; a shelf title is printed only
    /// when it is one of YouTube's own generic headings.
    #[tokio::test]
    #[ignore = "uses the owner's browser session; prints counts and generic headings only"]
    async fn live_diagnose_home() {
        const GENERIC: [&str; 10] = ["Mixed for you", "Quick picks", "Listen again", "Recommended albums", "Recommended playlists",
            "Your mixes", "Recommended music videos", "From the community", "Long listening", "New releases"];
        let session = tokio::task::spawn_blocking(crate::session::live_session).await.unwrap().unwrap();
        let client = Client::new();
        let mut body = json!({"browseId": "FEmusic_home"});
        let mut first_mix: Option<String> = None;
        for page in 0..4 {
            let response = client.post("browse", body.clone(), &session).await.unwrap();
            for (n, shelf) in parse_all(&response, "musicCarouselShelfRenderer").into_iter().enumerate() {
                let title = super::parse::runs_text_pub(&shelf["header"]["musicCarouselShelfBasicHeaderRenderer"]["title"]);
                let shown = if GENERIC.iter().any(|g| title.eq_ignore_ascii_case(g)) { title.clone() } else { format!("<{} chars>", title.len()) };
                let mut kinds = std::collections::BTreeMap::<String, usize>::new();
                for item in shelf["contents"].as_array().into_iter().flatten() {
                    if let Some(two) = item.get("musicTwoRowItemRenderer") {
                        let kind = endpoint_kind(two);
                        if first_mix.is_none() && kind.contains("RDTMAK") {
                            let nav = &two["navigationEndpoint"];
                            first_mix = nav["browseEndpoint"]["browseId"].as_str().or(nav["watchPlaylistEndpoint"]["playlistId"].as_str()).map(str::to_string);
                        }
                        *kinds.entry(format!("two/{kind}")).or_default() += 1;
                    } else if item.get("musicResponsiveListItemRenderer").is_some() {
                        *kinds.entry("song".into()).or_default() += 1;
                    } else if let Some(key) = item.as_object().and_then(|o| o.keys().next()) {
                        *kinds.entry(key.clone()).or_default() += 1;
                    }
                }
                println!("page {page} shelf {n} {shown}: {kinds:?}");
            }
            let token = parse_all(&response, "nextContinuationData").first().and_then(|c| c["continuation"].as_str()).map(str::to_string);
            match token {
                Some(token) => body = json!({"continuation": token}),
                None => break,
            }
        }
        if let Some(id) = first_mix {
            let browse = if id.starts_with("VL") { id.clone() } else { format!("VL{id}") };
            match client.playlist(&browse, None, &session).await {
                Ok(page) => println!("mix as playlist: items={} continuation={}", page.items.len(), page.continuation.is_some()),
                Err(error) => println!("mix as playlist: error {error}"),
            }
        }
    }

    fn parse_all<'a>(node: &'a Value, key: &str) -> Vec<&'a Value> {
        let mut out = Vec::new();
        fn walk<'a>(node: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
            match node {
                Value::Object(map) => map.iter().for_each(|(k, v)| {
                    if k == key {
                        out.push(v);
                    }
                    walk(v, key, out);
                }),
                Value::Array(items) => items.iter().for_each(|v| walk(v, key, out)),
                _ => {}
            }
        }
        walk(node, key, &mut out);
        out
    }

    /// Where like status appears: per list kind, how many items carry a `likeStatus` and with
    /// which values, and the JSON path keys above the first one. Counts and key names only.
    #[tokio::test]
    #[ignore = "uses the owner's browser session; prints counts and key names only"]
    async fn live_diagnose_like_status() {
        fn paths(node: &Value, trail: &mut Vec<String>, out: &mut Vec<String>) {
            match node {
                Value::Object(map) => {
                    for (k, v) in map {
                        if k == "likeStatus" {
                            out.push(format!("{}={}", trail.iter().rev().take(6).rev().cloned().collect::<Vec<_>>().join("/"), v));
                        }
                        trail.push(k.clone());
                        paths(v, trail, out);
                        trail.pop();
                    }
                }
                Value::Array(items) => items.iter().for_each(|v| paths(v, trail, out)),
                _ => {}
            }
        }
        let session = tokio::task::spawn_blocking(crate::session::live_session).await.unwrap().unwrap();
        let client = Client::new();
        let home = client.home_shelves(&session).await.unwrap();
        let mix = home.iter().flat_map(|s| &s.playlists).find(|p| p.id.starts_with("VLRDTMAK")).map(|p| p.id.clone()).unwrap();
        for (kind, endpoint, body) in [
            ("liked", "browse", json!({"browseId": LIKED_SONGS})),
            ("mix", "browse", json!({"browseId": mix})),
            ("search", "search", json!({"query": "beatles", "params": SONGS_FILTER})),
        ] {
            let response = client.post(endpoint, body, &session).await.unwrap();
            let mut out = Vec::new();
            paths(&response, &mut Vec::new(), &mut out);
            let mut counts = std::collections::BTreeMap::<String, usize>::new();
            out.iter().for_each(|p| *counts.entry(p.clone()).or_default() += 1);
            println!("{kind}: {counts:#?}");
        }
    }

    /// Track counts the panel would get for Likes and each library playlist. Counts only.
    #[tokio::test]
    #[ignore = "uses the owner's browser session; prints counts only"]
    async fn live_diagnose_track_lists() {
        let session = tokio::task::spawn_blocking(crate::session::live_session).await.unwrap().unwrap();
        let client = Client::new();
        let mut ids = vec![LIKED_SONGS.to_string()];
        ids.extend(client.library_playlists(&session).await.unwrap().into_iter().map(|p| p.id));
        for id in ids {
            let kind = if id == LIKED_SONGS { "liked".to_string() } else { format!("playlist {}", &id[..id.len().min(6)]) };
            match client.playlist(&id, None, &session).await {
                Ok(page) => println!(
                    "{kind}: items={} available={} continuation={}",
                    page.items.len(),
                    page.items.iter().filter(|t| t.available).count(),
                    page.continuation.is_some()
                ),
                Err(error) => println!("{kind}: error {error}"),
            }
            let raw = client.post("browse", json!({"browseId": id}), &session).await.unwrap();
            let (mut counts, mut more) = (Default::default(), false);
            count_items(&raw, &mut counts, &mut more);
            let text = raw.to_string();
            println!(
                "  raw: multiRow={} responsiveItems={} playlistItemData={} videoId={} twoRow={counts:?}",
                text.matches("musicMultiRowListItemRenderer").count(),
                text.matches("musicResponsiveListItemRenderer").count(),
                text.matches("playlistItemData").count(),
                text.matches("\"videoId\"").count()
            );
        }
    }

    /// Prints which cookies are sent (names, domains, lengths: no values) and what YouTube answers.
    #[tokio::test]
    #[ignore = "uses the owner's browser session; prints diagnostics without secrets"]
    async fn live_diagnose_library_request() {
        let session = tokio::task::spawn_blocking(crate::session::live_session).await.unwrap().unwrap();
        for line in session.describe() {
            println!("cookie: {line}");
        }
        let result = Client::new().post("browse", json!({"browseId": "FEmusic_liked_playlists"}), &session).await;
        println!("result: {:?}", result.as_ref().map(|_| "ok"));
    }

    #[tokio::test]
    #[ignore = "uses the owner's browser session and the network; run with --ignored"]
    async fn live_library_has_playlists() {
        let session = tokio::task::spawn_blocking(crate::session::live_session).await.unwrap().unwrap();
        let client = Client::new();
        let playlists = client.library_playlists(&session).await.unwrap();
        assert!(!playlists.is_empty(), "expected at least one playlist in the library");
        let liked = client.playlist(LIKED_SONGS, None, &session).await.unwrap();
        assert!(!liked.items.is_empty(), "expected liked songs");
    }

    /// Records the owner's library and liked songs as sanitized fixtures (titles and names replaced).
    /// Writes sanitized copies of the first four home pages as `home_0.json` … `home_3.json`.
    #[tokio::test]
    #[ignore = "uses the owner's browser session; writes sanitized fixtures"]
    async fn capture_home_fixtures() {
        let session = tokio::task::spawn_blocking(crate::session::live_session).await.unwrap().unwrap();
        let client = Client::new();
        let root = env!("CARGO_MANIFEST_DIR");
        let raw_dir = tempfile::tempdir().unwrap();
        let mut body = json!({"browseId": "FEmusic_home"});
        for page in 0..4 {
            let value = client.post("browse", body.clone(), &session).await.unwrap();
            let name = format!("home_{page}.json");
            let raw = raw_dir.path().join(&name);
            std::fs::write(&raw, serde_json::to_vec(&value).unwrap()).unwrap();
            let status = std::process::Command::new("python3")
                .arg(format!("{root}/scripts/trim_fixture.py"))
                .arg(&raw)
                .arg(format!("{root}/tests/fixtures/{name}"))
                .arg("--sanitize")
                .status()
                .unwrap();
            assert!(status.success());
            let Some(token) = parse_all(&value, "nextContinuationData").first().and_then(|c| c["continuation"].as_str()) else { break };
            body = json!({"continuation": token});
        }
    }

    /// Writes sanitized copies of the podcast lists ("New Episodes", "Episodes for later").
    #[tokio::test]
    #[ignore = "uses the owner's browser session; writes sanitized fixtures"]
    async fn capture_podcast_fixtures() {
        let session = tokio::task::spawn_blocking(crate::session::live_session).await.unwrap().unwrap();
        let client = Client::new();
        let root = env!("CARGO_MANIFEST_DIR");
        let raw_dir = tempfile::tempdir().unwrap();
        let library = client.post("browse", json!({"browseId": "FEmusic_liked_playlists"}), &session).await.unwrap();
        let text = library.to_string();
        let start = text.find("\"VLRDPN").expect("no New Episodes list in the library") + 1;
        let new_episodes = &text[start..start + text[start..].find('"').unwrap()];
        for (id, name) in [(new_episodes, "podcast_new_episodes.json"), ("VLSE", "podcast_saved_episodes.json")] {
            let value = client.post("browse", json!({"browseId": id}), &session).await.unwrap();
            let raw = raw_dir.path().join(name);
            std::fs::write(&raw, serde_json::to_vec(&value).unwrap()).unwrap();
            let status = std::process::Command::new("python3")
                .arg(format!("{root}/scripts/trim_fixture.py"))
                .arg(&raw)
                .arg(format!("{root}/tests/fixtures/{name}"))
                .arg("--sanitize")
                .status()
                .unwrap();
            assert!(status.success());
        }
    }

    #[tokio::test]
    #[ignore = "uses the owner's browser session; writes tests/fixtures/library_playlists.json and liked_songs.json"]
    async fn capture_private_fixtures() {
        let session = tokio::task::spawn_blocking(crate::session::live_session).await.unwrap().unwrap();
        let client = Client::new();
        let root = env!("CARGO_MANIFEST_DIR");
        let raw_dir = tempfile::tempdir().unwrap();
        for (body, name) in [
            (json!({"browseId": "FEmusic_liked_playlists"}), "library_playlists.json"),
            (json!({"browseId": LIKED_SONGS}), "liked_songs.json"),
        ] {
            let value = client.post("browse", body, &session).await.unwrap();
            let raw = raw_dir.path().join(name);
            std::fs::write(&raw, serde_json::to_vec(&value).unwrap()).unwrap();
            let status = std::process::Command::new("python3")
                .arg(format!("{root}/scripts/trim_fixture.py"))
                .arg(&raw)
                .arg(format!("{root}/tests/fixtures/{name}"))
                .arg("--sanitize")
                .status()
                .unwrap();
            assert!(status.success());
        }
    }
}
