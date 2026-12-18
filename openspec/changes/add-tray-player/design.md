# Design

## Context

Greenfield Rust project on the owner's Mac (Apple Silicon, Homebrew at `/opt/homebrew`, Rust 1.100).
See proposal.md for motivation and `docs/design.md` for the approved narrative. Requirements are in
the five capability specs of this change.

Hard constraints: macOS only; no web engine anywhere; the YouTube layer is unofficial and must stay
replaceable; the session never touches disk in plain text; the UI thread never waits on I/O.

Crate versions current on 2026-12-16 (`cargo search`): eframe/egui 0.38.1, tray-icon 0.28.0,
souvlaki 0.9.3, rodio 0.23.0, symphonia 0.6.1, symphonia-adapter-libopus 0.3.0,
reqwest 0.13.5, tokio 1.54.2, serde_json 1.0.157, sha1 0.11.0, tempfile 3.27.0.

## Goals / Non-Goals

**Goals:**
- One process, two kinds of threads: the UI/main thread (winit run loop, egui, tray, media controls)
  and background work (a tokio runtime for network and subprocesses, one audio thread).
- The YouTube layer is a crate-internal module with a narrow API, testable offline against recorded
  JSON fixtures.

**Non-Goals:**
- A plugin system, settings screen, or persistence of the queue between launches.
- A long-lived yt-dlp helper process (each extraction is a fresh `yt-dlp` run).

## Decisions

### D1. Module layout (single crate, binary `ytmusic-tray`)

```
src/
  main.rs            eframe bootstrap, activation policy, wires channels
  ui/                egui panel: tabs, lists, now-playing, states (no I/O)
  shell/             tray icon, context menu, panel positioning, tool check
  core/              Core actor: owns AppState, handles Command, emits Event
  session/           browser cookies → Session; SAPISIDHASH; redaction
  ytm/               InnerTube client + response parsers (models: Track, Playlist, Page)
  extract/           yt-dlp runner, format choice, link cache, prefetcher
  audio/             streaming buffer, decoder (Opus/AAC), player, queue
  media_keys/        souvlaki integration
tests/fixtures/      sanitized InnerTube JSON responses
scripts/bundle.sh    builds ytmusic-tray.app with LSUIElement
```

Why one crate: the program is small and single-user; module boundaries plus `pub(crate)` give the
isolation we need without workspace overhead.

### D2. Threads and messaging

The UI sends `Command` values (`Play{list, index}`, `Pause`, `Next`, `Seek(Duration)`,
`OpenPlaylist(id)`, `Search(String)`, `SignIn`, …) over a `tokio::sync::mpsc` channel to the Core
actor running on the tokio runtime. Core sends `Event` values (`LibraryLoaded`, `TrackChanged`,
`Progress`, `Error{scope, msg}`, `SignedOut`, …) back over a `std::sync::mpsc` channel and calls
`egui::Context::request_repaint()`. The UI drains events at the top of each frame and renders from
its own view-model copy. Alternatives: shared `Arc<Mutex<State>>` (simpler but invites UI-thread
blocking) — rejected.

### D3. Menu bar shell

- eframe owns the main thread. Set `ActivationPolicy::Accessory` through eframe's
  `NativeOptions::event_loop_builder` hook (winit macOS extension), so no Dock icon.
- Create the `TrayIcon` inside the eframe app's creation closure (tray-icon requires the macOS event
  loop to be running). Read `TrayIconEvent`/`MenuEvent` from their global receivers each frame and
  also install an event handler that calls `request_repaint` so clicks wake a hidden window.
- The panel is one borderless, non-resizable viewport (~360×600, always-on-top, rounded corners). Show/hide with
  `ViewportCommand::Visible`; position with `ViewportCommand::OuterPosition` from the click event's
  icon rectangle (convert physical → logical with the screen scale). Hide when
  `viewport().focused` turns false, and on any mouse click in another app (a global `NSEvent`
  monitor, which needs no permission for mouse events): focus loss alone misses clicks that move no
  focus, such as on the desktop when the panel never became key (2026-12-18).
- Alternative: a native `NSPopover` via objc2 — nicer look but much more unsafe glue; rejected for v1.

### D4. Session from a chosen browser

- The owner chooses the browser on the signed-out screen, which lists the installed ones (found by
  bundle id through NSWorkspace); the choice is saved in `ytmusic-tray/browser` under Application
  Support, and nothing else is. Chosen 2026-12-18 over Chrome alone. Each browser keeps cookies its
  own way:
  - Chromium (Chrome, Arc, Brave, Edge, Vivaldi, Opera): `session::chromium` reads the Default
    profile's `Cookies` in-process. The browser's "… Safe Storage" password comes through
    Security.framework, so the Keychain prompt and an "Always Allow" name this app; PBKDF2-SHA1
    (`saltysalt`, 1003 rounds) gives the AES-128-CBC key; the database is opened read-only with
    `immutable=1`, selecting only the four hosts a browser sends to music.youtube.com; from
    database version 24 a 32-byte host hash is stripped. Paths and Keychain names follow rookie's
    table. Changed on 2026-12-17 from rookie 0.5.6, which fetched the password by running
    `/usr/bin/security`: an "Always Allow" then trusted that tool, letting any process of the user
    read the key without a prompt (security review).
  - Firefox: `session::firefox` finds the default profile in `profiles.ini` (the `[Install…]`
    entry, else `Default=1`, else the first; a path leaving Firefox's folder is refused) and reads
    `moz_cookies` from `cookies.sqlite`, unencrypted, read-only with `immutable=1`. Changes still in
    the write-ahead log are not seen, so a sign-in made a moment ago may appear only after Firefox
    closes; copying the database to read it whole was rejected, as it would put every cookie of
    every site in a temporary file.
  - Safari: `session::safari` parses `Cookies.binarycookies` in the Safari container, keeping only
    YouTube's cookies.
- Every browser's data is guarded by macOS privacy protection, so reading starts by opening the
  file: a refusal is `PrivacyBlocked`, and the panel runs the Full Disk Access step (D11) before any
  Keychain prompt. Wrap in `spawn_blocking`.
- Replaced on 2026-12-18: a sign-in pasted from the developer tools and kept in the app's Keychain
  item, made to avoid Full Disk Access. The owner found the steps too hard and chose this flow, with
  the browser of their choice. Version 0.1.2 builds that had kept a pasted sign-in delete its
  Keychain item at start. Rejected as well: signing in inside the app, which Google blocks in
  embedded web views; Google OAuth, which gives no music streaming; a browser extension, as more to
  install.
- `Session { cookies: Vec<(String, String)> }` with a manual `Debug` that prints only cookie names.
  No `Serialize`. Signed-in iff `SAPISID` (or `__Secure-3PAPISID`) is present.
- Auth header per request: `SAPISIDHASH {ts}_{hex(sha1("{ts} {SAPISID} https://music.youtube.com"))}`
  plus `Cookie`, `Origin: https://music.youtube.com`, `X-Goog-AuthUser: 0`.
- Refresh policy (spec: Session refresh on rejection): Core wraps every `ytm` call; on
  `YtmError::SignedOut` it re-reads cookies from the chosen browser once, retries once, otherwise
  emits `SignedOut`. A re-read that fails for another reason than a missing session (Keychain
  denied, file refused) keeps the session.

### D5. InnerTube client (`ytm`)

- `POST https://music.youtube.com/youtubei/v1/{browse|search|next}?prettyPrint=false` with
  `context.client = { clientName: "WEB_REMIX", clientVersion: "1.<yyyymmdd>.01.00", hl: "en" }`.
- Endpoints (mirror ytmusicapi): library playlists `browseId=FEmusic_liked_playlists`; liked songs
  `VLLM`; playlist `VL<playlistId>`; continuations via the continuation token; search with the
  songs-only `params` filter; radio via `next` with `playlistId = RDAMVM<videoId>`.
- Public API (all async, all return `Result<_, YtmError>`):
  `library_playlists() -> Vec<Playlist>`, `playlist(id, cont: Option<String>) -> Page<Track>`,
  `liked(cont) -> Page<Track>`, `search_songs(q) -> Vec<Track>`, `radio(video_id) -> Vec<Track>`.
- Generated playlists (asked for by the owner on 2026-12-16; kept on the Mac, as recommended, after
  the owner did not choose between the Mac and the account): seeds are the liked songs, up to 300
  (three Likes pages). Three seed groups of 4 available songs start at 0, n/3 and 2n/3 of the
  newest-first list, so one playlist follows recent taste and two older taste. Each seed's radio
  (`next` with `RDAMVM<id>`, ~50 songs) is merged round-robin per group, skipping liked songs,
  songs taken by an earlier group and repeats, up to 25. A playlist is named "Схоже на A, B" after
  the first two distinct seed artists. 3 Likes pages + 12 radio calls per build, only on request.
  Stored as JSON in `generated.json` beside the likes journal; song data only.
- Recommended playlists (added at the owner's request on 2026-12-16, whose library has no
  playlists): `FEmusic_home` and up to 3 continuation pages, read as `musicCarouselShelfRenderer`
  shelves. Only `musicTwoRowItemRenderer` items with a `browseEndpoint` to a `VL…` id are kept;
  a mix such as `VLRDTMAK…` browses like a playlist (100 tracks per page, with continuation).
  Shelves left with no playlist are dropped. Albums (`MPRE`), radios (`watchEndpoint` `RD…`) and
  songs stay out: each would need its own player path.
- Podcasts (added at the owner's request on 2026-12-16): the library response also carries the podcast
  lists "Episodes for later" (`VLSE`) and the "New Episodes" auto playlist (`VLRDPN…`). They go to
  the Podcasts tab instead of Playlists. Their episodes are `musicMultiRowListItemRenderer` items
  (title, show in `secondTitle`, spoken duration such as "1 hr 29 min", `onTap.watchEndpoint.videoId`)
  and are parsed into `Track`, so they play through the same player as songs.
- Parsers are pure functions `fn parse_*(serde_json::Value) -> Result<_, YtmError>` that walk the
  renderer tree defensively (missing optional fields → `None`, missing required → `YtmError::Parse`).
  This is what lets the spec's "response cannot be parsed" scenario surface as a list error.
- `YtmError::SignedOut` when HTTP 401/403 or when a library browse returns the signed-out prompt
  instead of content.

### D6. Extraction and link cache (`extract`)

- Run `yt-dlp --cookies <tmp> --no-playlist -J -f 774/251/141/140 https://music.youtube.com/watch?v=<id>`
  with a 30 s timeout. Parse `url`, `format_id`, `duration`, `http_headers`, and the link's `expire`
  query parameter.
- The cookie file is a `tempfile::NamedTempFile` (mode 0600) in Netscape format inside
  `$TMPDIR/ytmusic-tray-cookies` (0700, refused if it is a link or another user's), dropped
  (deleted) right after the process exits. yt-dlp rewrites the jar when it exits, so Quit first
  kills running yt-dlp processes and then deletes every cookie file; startup deletes what a
  killed or crashed run left (also old `ytm-cookies-*` straight in `$TMPDIR`).
- yt-dlp runs from its real path, only if this user or root owns it and it is not group- or
  world-writable, with `--ignore-config --no-plugin-dirs`, a cleared environment (HOME, TMPDIR,
  locale) and the fixed PATH `/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin` (Deno is found
  there; an `.app` launched from Finder has no shell PATH). Video ids must match
  `[A-Za-z0-9_-]{11}`; stream links must be https on `*.googlevideo.com`, and only User-Agent,
  Accept* and Sec-Fetch* headers from yt-dlp are sent on.
- `LinkCache: HashMap<VideoId, StreamLink>`, entry valid until `expire - 5 min`.
- Prefetcher: a priority queue drained by one worker (concurrency 1). User-initiated plays jump the
  queue and run immediately (not limited by the worker). On opening a list, enqueue its first 5
  tracks; whenever the current track changes, enqueue the 4 available tracks after the next one
  (the player loads the next one itself). Measured on 2026-12-16 with `YTMUSIC_TRACE=1`: a prepared
  track starts in 0.1–0.4 s, an unprepared one waits ~4 s for yt-dlp. Skipping faster than one
  track per ~4 s still outruns the single worker; the owner chose to keep concurrency 1.

### D7. Audio (`audio`)

- `StreamBuffer`: downloads the link with reqwest in ranged chunks of 1 MiB (YouTube throttles
  unranged requests) into a growable buffer; exposes a blocking `Read + Seek` handle that waits on a
  `Condvar` until requested bytes arrive. Total length from the first response's `Content-Range`.
  Seeking beyond downloaded data restarts downloading from that offset.
- Decoding: symphonia 0.6 with `isomp4`, `aac`, `mkv` features; Opus through
  `symphonia-adapter-libopus` registered in a custom `CodecRegistry`. If the adapter cannot be made to
  work with symphonia 0.6, fall back to AAC (`-f 141/140`) and record it in this design (spec
  "Best available audio quality" still prefers Opus; the fallback is a temporary deviation to fix).
- Spike result (task 1.4, 2026-12-16): symphonia 0.6.1 + symphonia-adapter-libopus 0.3.0 decode
  WebM/Opus (251, 48 kHz) and MP4/AAC (140, 44.1 kHz) and rodio 0.23 plays them. The adapter's
  bundled libopus needs cmake, so it is built with `default-features = false` and links Homebrew's
  libopus statically through `build.rs` (it copies `libopus.a` into a search directory of its own, so the
  link works from any working directory; `.cargo/config.toml` was tried first and only applied when
  cargo ran inside the project folder): the built app does not need libopus at runtime. rodio's own decoder pulls symphonia 0.5, so rodio is used with
  `default-features = false, features = ["playback"]` and gets samples from our own decoder.
- Live formats (task 1.3, owner's Premium account, first liked track, 2026-12-16): 249, 250, 251
  (Opus ~130k), 140 (AAC 130k), 141 (AAC 258k), 774 (Opus 257k). Both Premium formats are offered,
  so the order `774/251/141/140` gets Opus 256 kbps. A public track without cookies offered only
  up to 251/140.
- Extraction timing measured on a public track: `yt-dlp -F` ≈ 3.5 s, confirming the need to prefetch.
- Player: rodio output stream + one `Sink`. Each track is a rodio `Source` wrapping the symphonia
  decoder. The prepared next track is appended to the same `Sink` before the current one ends, which
  removes the loading gap (not sample-accurate gapless; out of scope).
- 403 on a chunk → ask `extract` for a fresh link once (bypassing cache), resume at the same byte
  offset; second failure → `Event::Error` and `Next`.
- Previous: restart if position > 3 s, else previous queue item.
- Fresh links (measured 2026-12-16, two runs): a link yt-dlp has just returned answers 403 for about
  3 s, then works. So `StreamBuffer` treats 403 as "not yet" while the link is younger than 10 s
  (`StreamLink.obtained_at`) and retries the same link every 250 ms; only an older link is renewed.
  Measured on a public track: cold start (yt-dlp + warm-up + first chunk) ≈ 5 s; a prepared link
  starts in ≈ 0.3 s, inside the spec's 2 s.
- Structure: `audio::queue` (pure queue), `audio::player` (state machine that answers inputs with
  effects: load, fetch radio, failed, changed), `audio::output` (rodio behind a trait; the device
  stream lives on its own thread because it is not `Send`), `audio::loader` (link → download →
  decoder). The Core runs loads and radio fetches as tasks and ticks the player every 250 ms.
- Playback state reaches the panel as a shared latest snapshot (`CoreHandle.playback`), not as
  events: a hidden panel does not run frames, so per-tick events would pile up.
- Decoding happens in rodio's output callback; a read that waits for a chunk not yet downloaded
  (seek far ahead) blocks the callback briefly. Acceptable because downloads run far faster than
  playback; a decode thread with a ring buffer is the fix if it ever glitches.

### D8. Media controls

souvlaki `MediaControls` created on the main thread after the event loop starts; its callback
forwards `MediaControlEvent` into the Command channel. Core pushes metadata (title, artist,
`cover_url`, duration) and playback state/position on every change and every ~5 s.

### D9. UI (compact player chosen by the owner on 2026-12-17, replacing the large artwork of 2026-12-16)

```
┌───────────────────────────────────┐  translucent blurred background, rounded corners
│ ┌────┐ Title (bold)    ♡  ⏮ ⏸ ⏭  │  52 px artwork, title, Artist — Album, like, transport
│ └────┘ Artist — Album             │
│ 1:15 ━━━━━━○──────── -2:18 🔈 ━━━ │  thin seek bar, elapsed / -remaining, volume
│ [Queue][Playlists][Likes][Pods][⌕]│  segmented control
│ ───────────────────────────────── │
│  list rows with 40 px thumbnails  │  only this part scrolls
└───────────────────────────────────┘
```

- The compact player and the tabs stay at the top; only the list below them scrolls, and each tab
  keeps its own scroll position. The first layout had full-width artwork that scrolled away with
  the list and a compact bar pinned once it was out of view; the owner preferred the controls and
  tabs always in view and the height given to the list. Video stills from radio (`i.ytimg.com`,
  16:9 inside 4:3) are cropped to their center square.
- Accessibility: egui exposes its widgets to VoiceOver through AccessKit, but the controls painted
  by hand have no name of their own, so each one reports a `WidgetInfo`: buttons by their action
  ("Пауза", "Наступна"), tabs with their selected state, list rows as "title, artist, duration,
  зараз грає", the seek and volume bars as sliders with a read-out value ("0:31 з 4:38", "80%") and
  VoiceOver's Increment/Decrement. Keyboard: Tab and the arrows move the focus, drawn as a blue
  ring; on a slider the left/right arrows step it (5 s, 5 %); Space plays/pauses when no control
  has the focus, Esc closes the panel, Cmd+F opens the search. Cut titles show their full text in
  a tooltip. "Reduce transparency" or "Increase contrast", read once at start, keep the solid
  background; on it secondary text has a contrast of 5.8:1 and the accent 4.7:1.
- Debug builds read `YTMUSIC_FORCE_STATE=loading|error|empty` and show that state in every list,
  to check each state's look (task 7.1).
- General macOS look only: no Apple logos, icons or artwork. Buttons are drawn as simple vector
  shapes in egui. The one exception, asked for by the owner on 2026-12-17: the menu bar icon is the
  system's SF Symbol through `NSImage`, drawn by macOS and not bundled: `pause.circle` while music
  plays (changed from a drawn record on 2026-12-18 at the owner's request), `play.circle`
  otherwise, with drawn fallbacks of the same shapes. A click opens the panel; a right click or
  Control-click opens the menu (Play or Pause, named after what it will do, and Quit), the
  standard macOS gesture, so the icon does no playback of its own. The menu's first two lines
  show what the app uses, measured on the press that opens it (`getrusage` for processor time,
  averaged since launch so nothing samples in between; `proc_pid_rusage` for the physical
  footprint, Activity Monitor's Memory column).
- Cost: the app should use next to nothing while it plays in the background. The menu bar icon is
  therefore still and changes only with the state: macOS redraws every copy of a status item on
  each change, and an 8-frames-a-second icon measured about a tenth of a core on the main thread
  plus as much again in drawing. Motion lives only in the open panel: the playing track's artwork
  becomes a record (dark disc with grooves, the cover as a round label drawn as one textured fan)
  that turns at 33⅓ rpm, 20 frames a second, only while that row is drawn; it stops where it is
  when paused. With "Reduce motion" on it never turns.
- Memory (measured 2026-12-18 with `footprint` and `malloc_history`): with the panel open the
  Metal driver holds 85 MB or more for drawing it (OpenGL measured worse, 114 MB plus 17 MB of
  surfaces), and macOS gives it back once the panel hides. What stays: the system font is mapped
  read-only instead of read into memory (7.7 MB), eframe is kept from setting its own 4 MB app
  icon (the bundle's icon stays), and covers are forgotten each time the panel hides and come back
  from the disk cache when it reopens.
- Language (owner, 2026-12-17): Ukrainian when it is the first language macOS gives the app
  (`NSLocale.preferredLanguages`, which follows a per-app language too), English otherwise. Every
  text is a Ukrainian–English pair in the code (`i18n::t`, `trf!`), no resource files; the bundle
  declares `uk` and `en` so macOS offers the choice per app. YouTube's own shown texts (library,
  home) are asked for in the same language; parsed lists stay `hl=en`. Tests read Ukrainian.
- Tabs are icons without labels (queue, note, heart, microphone, magnifier), drawn in egui like
  the other controls, in equal cells; the tab's name shows as a tooltip on hover and is what
  VoiceOver reads.
- Readability (owner, 2026-12-17): text at 12.5–16 pt, rows 60 pt, buttons 34–40 pt; secondary
  text 7.5:1, unavailable tracks 3.8:1 with "недоступно" written out; the playing track has bars
  as a record as well as the accent color; tabs are as wide as their labels; the translucent
  background is dense enough to keep about 4:1 over a light desktop.
- Background: an `NSVisualEffectView` (material `.popover`/`.hudWindow`, blending behind window)
  inserted under the egui view through the same AppKit access as D3, with a transparent eframe
  viewport and a transparent egui panel fill. Fallback if the GPU surface cannot be made
  transparent: solid dark background with the same layout.
- Font: the system font (SF Pro) via eframe's system font provider; fall back to egui's default.
- When nothing plays yet, the artwork area shows a neutral placeholder and the controls are dimmed.
- Each list has its own `Loading | Loaded | Error(msg)` state with Retry; unavailable tracks are
  greyed. Artwork at 120 px for the player, 60 px in lists, through `egui_extras` image loaders
  (`http`, `image` with jpeg/webp) with a disk cache under `~/Library/Caches/ytmusic-tray/`.

### D10. Tool check

At start, check `yt-dlp` and `deno` on the extended PATH (`which`-style lookup). libopus is linked
statically at build time (see D7), so it needs no runtime check. Missing → panel shows the tool and
`brew install <name>`.

### D11. Logging

`tracing` + `tracing-appender` daily file in `~/Library/Logs/ytmusic-tray/`. Never log `Session`,
request headers, stream URLs (they embed signed parameters) or yt-dlp command lines with paths to
cookie files; log video ids and error kinds only.

### D12. Bundle

`scripts/bundle.sh` runs `cargo build --release` and assembles `target/ytmusic-tray.app` with a
hand-written `Info.plist` (`LSUIElement=true`, bundle id `local.ytmusic-tray`). Chosen over
cargo-bundle to keep the plist explicit. No Apple signature; the owner allows it once in System Settings.
The app is called «Дзиґа» (a spinning top) in Finder, the menu bar tooltip and the sign-in screen;
its icon, a spinning record, is drawn by `scripts/make-icon.py`. The bundle id `local.ytmusic-tray`,
the binary and the data folders keep the old name, so existing grants and data stay valid.
Found on 2026-12-16: launched from the bundle, macOS privacy protection denies reading Chrome's
cookie database (TCC `SystemPolicyAppDataDetailed`; from the terminal the terminal's own grant
applied), and the same holds for the other browsers. The owner grants Full Disk Access to the app
once. That protection never prompts (tccd: "does not allow prompting") and no app can grant it
itself, so the access step opens the Full Disk Access list and shows a tile the owner drags straight
into it: an AppKit dragging session with the bundle's file URL (`shell::drag`). Meanwhile the panel
floats above other windows and hides neither on focus loss nor on a click elsewhere. After launch
the panel opens by itself while there is a step for the owner (choose a browser, grant access,
install a tool); the access step checks every 2 s, with one `open` of a file and no Keychain,
whether the grant is on, then signs in by itself. The installer's closing page says what the steps
are. An installer page that waits for the grant was rejected: Installer cannot ask macOS about
another app's grant, and the Keychain prompt only appears when the app itself reads the key. An ad-hoc signature ties the grants to the binary's hash, so
they had to be given again after each rebuild. Since 2026-12-17 `bundle.sh` signs with a self-signed certificate made once per
Mac by `scripts/make-signing-cert.sh`; the
designated requirement becomes `identifier "local.ytmusic-tray" and certificate leaf = H"…"`, so
Full Disk Access and the Keychain grant survive rebuilds, and builds handed to others keep their
grants across updates signed with the same certificate. Rejected: a requirement on the identifier
alone, which any program claiming the identifier would satisfy; a paid Developer ID, which the
owner does not need for personal use. Without the certificate `bundle.sh` falls back to ad-hoc.
Anyone who can sign with that key can mint code the grants trust, a browser's Safe Storage key
included (it decrypts every cookie of that browser), on the owner's Mac and on every Mac that runs a build from it. So the
key is non-extractable and lives in its own keychain `ytmusic-tray-signing.keychain-db` with its own
password and a 60-second auto-lock; `bundle.sh` finds the identity there by exact name and locks the
keychain after signing. Rejected: keeping it in the login keychain with `codesign` trusted, where
any program running as the owner could sign silently.
`scripts/bundle.sh --pkg` builds an installer for other people, with a Ukrainian install note
(`scripts/install-note.txt`) as its text page: arm64 only, macOS 13 or later, the builder's home
folder remapped out of the binary, symbols stripped. It installs into /Applications, quits a
running copy first and starts the new one for the logged-in user. Recipients open the installer
once through Privacy & Security → Open Anyway, since there is no Developer ID signature or
notarization; the app it installs carries no quarantine flag, so macOS never runs it from an App
Translocation mount. Rejected: a zip, whose app ran translocated when opened where it was unpacked
and hung once that mount was removed after the app was moved. Accepted on 2026-12-18: the installer
is unsigned and its scripts run as root (preinstall quits the logged-in person's copy, postinstall
starts the new one as that person), so whoever could replace the release asset would get root on
the Macs that install it, not only the person's files. The check is the SHA-256 that `bundle.sh`
prints and the release notes carry, which the README asks recipients to compare before opening;
a Developer ID Installer signature with notarization would close it and is rejected for the same
reason as a Developer ID for the app.

## Risks / Trade-offs

- [Google changes InnerTube responses] → parsers are pure and fixture-tested; failures surface as a
  list error with Retry, playback keeps going; fixing means updating one parser and its fixture.
- [yt-dlp breaks or slows down] → `brew upgrade yt-dlp` fixes most; prefetching hides latency.
- [Format 774 not offered to this account] → task 1.3 checks live formats first; the format order
  falls through to 251/141/140.
- [symphonia-adapter-libopus incompatible with symphonia 0.6] → AAC fallback in D7.
- [A browser changes how it stores cookies] → update that browser's reader (each format is
  unit-tested); the symptom is a sign-in error, not a crash.
- [Account flagged for third-party client use] → accepted by the owner; low request volume
  (prefetch concurrency 1, no bulk crawling) keeps the footprint small.
- [tray-icon + eframe event loop interplay on macOS] → task group 2 builds the shell first, before
  any YouTube code, so problems show up early.
