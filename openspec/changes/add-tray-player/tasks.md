# Tasks

## 1. Project setup and live format check

- [x] 1.1 Create the Cargo binary crate `ytmusic-tray` with the module layout of design D1 (empty modules), `.gitignore` for `target/`, and verify `cargo build` succeeds
- [x] 1.2 Install external tools with `brew install yt-dlp deno opus` and verify `yt-dlp --version`, `deno --version` and `pkg-config --modversion opus` all print versions
- [ ] 1.3 With Chrome signed in, run `yt-dlp --cookies-from-browser chrome -F https://music.youtube.com/watch?v=<any liked track>` and record in design.md D7 which of 774/251/141/140 are offered; verify the note is committed
- [x] 1.4 Spike: decode the first 10 s of a format-774 (or 251) download with symphonia 0.6 + symphonia-adapter-libopus and play it through rodio; verify sound plays from `cargo run --example opus_spike`. If it cannot work, switch D6/D7 to AAC per the fallback and note it in design.md

## 2. Menu bar shell

- [x] 2.1 Bootstrap eframe with `ActivationPolicy::Accessory` and a hidden 360×520 borderless viewport; verify on `cargo run` that no Dock icon and no window appear
- [x] 2.2 Add the tray icon (template image) and left-click toggle that positions the panel under the icon from the click rect; verify open/close by clicking, and on a Retina screen the panel sits under the icon
- [ ] 2.3 Hide the panel on focus loss; verify clicking elsewhere hides it
- [ ] 2.4 Right-click menu with Play/Pause (no-op for now) and Quit; verify Quit exits the process
- [x] 2.5 Tool check (D10) with the extended PATH; unit-test the lookup with a fake PATH missing `yt-dlp`, and verify the panel shows `brew install yt-dlp` when run with `PATH=/usr/bin` and no Homebrew prefix fallback
- [x] 2.6 Core actor skeleton with `Command`/`Event` channels and `request_repaint` (D2); unit-test that a `Command::Ping` round-trips to an `Event::Pong`

## 3. Account session

- [x] 3.1 `session::sapisidhash(ts, sapisid, origin) -> String`; unit-test against a known vector computed with `printf '%s' "<ts> <sapisid> https://music.youtube.com" | shasum`
- [x] 3.2 `Session` with redacting `Debug` and no `Serialize`; unit-test that `format!("{:?}", session)` contains cookie names and no values
- [x] 3.3 `session::from_chrome() -> Result<Session, SessionError>` via rookie in `spawn_blocking`, with errors `NoYoutubeSession`, `AccessDenied`, `Other`; add an `#[ignore]` live test that asserts a signed-in session is found
- [x] 3.4 Netscape cookie file writer into `NamedTempFile`; unit-test the format and that file mode is 0600 and the file is gone after drop
- [x] 3.5 Auto sign-in on start and the "Sign in with Chrome" button with its three error messages (spec account-session); verify manually with Chrome signed in, and by temporarily pointing rookie at an empty profile
- [x] 3.6 Browser choice (D4): the signed-out screen lists the installed Chrome, Safari, Firefox, Arc, Brave, Edge, Vivaldi and Opera; readers for Chromium (Keychain key per browser), Firefox (`profiles.ini`, `cookies.sqlite`) and Safari (`Cookies.binarycookies`), each unit-tested on synthetic data; the choice is saved, "Choose another browser" in the menu forgets it; the Full Disk Access step works for every browser

## 4. YouTube Music library (`ytm`)

- [x] 4.1 HTTP client with the WEB_REMIX context and auth headers (D4/D5); `#[ignore]` live test that `library_playlists()` returns at least one playlist
- [x] 4.2 Capture sanitized fixtures (titles/ids replaced) for: library playlists, a playlist page + continuation, liked songs, song search, empty search, radio, signed-out response; commit under `tests/fixtures/`
- [x] 4.3 Parsers for each fixture returning `Playlist`/`Page<Track>`/`Vec<Track>` with `available: bool`; unit tests assert counts, the first item's fields, the continuation token, the empty-search case, and that a fixture with the contents node removed yields `YtmError::Parse`
- [x] 4.4 `SignedOut` detection and the Core retry-once policy (D4); unit-test with a fake `ytm` returning `SignedOut` then success (one re-read, success) and `SignedOut` twice (emits `Event::SignedOut`)
- [x] 4.5 Podcast lists from the library response ("New Episodes" `VLRDPN…`, "Episodes for later" `VLSE`) kept apart from playlists, and episodes (`musicMultiRowListItemRenderer`, spoken durations like "1 hr 29 min") parsed as tracks; unit-test against sanitized podcast fixtures
- [x] 4.6 Home shelves: the first pages of `FEmusic_home` (following continuations) parsed into shelves of playlists (`browseId` `VL…`: mixes `VLRDTMAK…`, curated `VLRDCLAK…`, community `VLPL…`), albums, artists, radios and songs left out; unit-test against a sanitized capture
- [x] 4.7 Like status of list tracks (`likeButtonRenderer.likeStatus` = `LIKE`) and the like call (`like/like`, `like/removelike` with `target.videoId`); unit-test the parse
- [x] 4.8 Generated playlists: pick three seed groups from the liked songs, merge the seeds' radios round-robin without liked songs and duplicates (25 each), name them after the seed artists; save/load `~/Library/Application Support/ytmusic-tray/generated.json`; unit-test the pick and the merge

## 5. Extraction and prefetch (`extract`)

- [x] 5.1 `extract::stream_link(video_id, &Session) -> Result<StreamLink, ExtractError>` running yt-dlp per D6 with timeout; unit-test JSON parsing and `expire` handling on a recorded `-J` output (URL redacted); `#[ignore]` live test returns format 774/251/141/140
- [x] 5.2 `LinkCache` with expiry margin; unit-test hit, miss, and expiry with an injected clock
- [x] 5.3 Prefetcher with priority queue, concurrency 1 and user-play bypass; unit-test ordering with a fake extractor that records call order and asserts max one background call in flight

## 6. Audio playback

- [x] 6.1 `StreamBuffer` with ranged 1 MiB downloads and blocking `Read + Seek`; unit-test against a local test HTTP server serving a file with Range support: sequential read, seek forward past downloaded data, seek back
- [x] 6.2 Decoder source for Opus/WebM and AAC/MP4; unit-test decoding small bundled sample files of each to a non-zero number of samples
- [x] 6.3 Player: queue, play from list index, pause/resume, next, previous (3 s rule), seek, volume; unit-test queue/previous logic without audio output
- [x] 6.4 Append the prepared next track to the sink before the current ends; verify by ear on a playlist that there is no loading pause between tracks
- [x] 6.5 Expired-link recovery and skip-on-failure (spec playback); unit-test with the local test server returning 403 once (recovers at same offset) and always (emits error and next)
- [x] 6.6 Radio continuation when the queue runs out; unit-test with a fake `ytm::radio` that the queue is extended and playback continues

## 7. Panel UI

- [x] 7.1 Segmented control Queue/Playlists/Likes/Podcasts/Search under the player (design D9) with per-list Loading/Loaded/Error+Retry states and greyed unavailable tracks; verify each state renders by forcing it from a debug build flag
- [x] 7.2 Compact player of design D9, pinned with the tabs above the scrolling list: artwork, title/artist, like, prev/play-pause/next, thin seek bar with elapsed/-remaining, volume, dimmed placeholder when idle; verify controls drive the player
- [ ] 7.3 Infinite scroll for playlist continuations; verify on a playlist longer than one page
- [x] 7.4 Thumbnails via egui_extras loaders with disk cache in `~/Library/Caches/ytmusic-tray/`; verify thumbnails appear and the cache directory fills
- [ ] 7.5 Icon shows playback (SF Symbol `pause.circle` while playing, `play.circle` otherwise, with drawn fallbacks; the icon changes only with the state; the playing track's artwork in the lists turns into a spinning record while the panel shows it, still when paused or under "Reduce motion"; tooltip and VoiceOver label with state and track); right click or Control-click opens the menu with Play or Pause and Quit; verify on the menu bar
- [x] 7.6 Translucent blurred background (NSVisualEffectView under a transparent egui view) and system font, with the solid dark fallback of D9; verify the desktop shows blurred through the panel
- [x] 7.7 Podcasts tab: the account's podcast lists; opening one lists its episodes, clicking an episode plays it; verify on the owner's New Episodes
- [x] 7.8 Playlists tab shows recommended shelves after the library (own Loading/Failed+Retry state); a recommended playlist opens and plays; verify on the owner's account
- [ ] 7.9 Heart in the player: like/unlike the current track through the Core, Likes list follows, revert and toast on failure; local journal `~/Library/Application Support/ytmusic-tray/likes.jsonl` (id, title, artists, liked/unliked, time); verify on the owner's account
- [ ] 7.10 Ukrainian interface: all app texts in Ukrainian, `hl=uk` for library and home (parsers of track lists and search keep `hl=en`, their bylines are parsed by English words); verify the tabs fit
- [x] 7.13 English interface when Ukrainian is not the first language of macOS (all texts in pairs, YouTube's shown texts in the same language, `CFBundleLocalizations` uk/en) and icon-only tabs with their names as tooltips; verify with the app's language set to English
- [x] 7.12 Accessibility (asked for by the owner on 2026-12-17): hand-drawn controls named for VoiceOver (buttons, tabs with their selected state, rows with title/artist/duration/"зараз грає", sliders with their read-out value and Increment/Decrement), keyboard focus ring, arrow keys on the sliders, Space/Esc/Cmd+F, tooltips with the full text of cut titles, solid background under "Reduce transparency"/"Increase contrast"; verify with VoiceOver on
- [x] 7.11 "Згенеровано для вас" section at the top of Playlists: build/refresh button, Loading/Failed+Retry, the three playlists open and play; verify on the owner's account

## 8. System media controls

- [x] 8.1 souvlaki on the main thread forwarding events into Core (D8); verify media keys play/pause/next/previous with the panel closed
- [ ] 8.2 Now Playing metadata, artwork, state and position updates; verify Control Center shows the track, pause there pauses, and dragging its progress bar seeks

## 9. Logging, bundle and end-to-end checks

- [ ] 9.1 tracing to `~/Library/Logs/ytmusic-tray/` with the redaction rules of D11; verify after a session that `grep -E 'SAPISID|SAPISIDHASH|googlevideo' ~/Library/Logs/ytmusic-tray/*` finds nothing
- [ ] 9.2 `scripts/bundle.sh` producing `ytmusic-tray.app` with `LSUIElement`; verify launching it from Finder shows only the menu bar icon and playback works (PATH extension finds yt-dlp)
- [ ] 9.3 End-to-end check against the spec: sign-in, playlists, likes, search, a prepared track sounds within 2 s, no pause between tracks, radio after the last track, media keys; verify the app process stays under 100 MB in Activity Monitor after an hour of playback
- [x] 9.4 Write `README.md` with install (brew tools), run, bundle and "when YouTube breaks" steps (`brew upgrade yt-dlp`, refresh fixtures); verify the commands in it run as written

## Workflow follow-up

- Run `openspec validate add-tray-player --strict` before implementation starts.
- Archive the change with `openspec archive add-tray-player` once all tasks are done.
