# Proposal

## Why

YouTube Music only runs as a heavy web page in a browser tab: it gets lost among other tabs, takes
hundreds of megabytes and opens slowly. The owner (single user, YouTube Premium) wants a light player
of their own that lives only in the macOS menu bar, opens instantly and plays their own library,
playlists included. The approved design narrative is `docs/design.md`.

## What Changes

- New native macOS app in Rust that lives only in the menu bar: no Dock icon, no main window.
- A small panel under the menu bar icon with search, the user's playlists, liked songs, the queue,
  the current track and playback controls.
- Sign-in by reusing the YouTube session of a browser the user chooses (Chrome and other Chromium
  browsers, Safari, Firefox); the session stays in memory only.
- Native audio playback at the best quality the Premium account gets, with links prepared ahead of
  time so a track starts in 1–2 seconds and the next one follows without a loading pause.
- Radio continuation when the queue runs out.
- Media keys and macOS Now Playing (Control Center) support.
- Out of scope for this change: video, lyrics, editing playlists or likes, offline downloads, true
  gapless playback, Windows/Linux, signing/notarization, multiple Google accounts or browser profiles.

## Capabilities

### New Capabilities

- `menu-bar-shell`: the app's presence on macOS — menu bar icon, panel show/hide, no Dock icon,
  startup checks for required external tools.
- `account-session`: signing in with a chosen browser's session, keeping it fresh, and how it is protected.
- `music-library`: browsing the user's playlists and liked songs, searching, and radio continuation.
- `playback`: playing tracks and queues, audio quality, preparing upcoming tracks, recovering from
  expired stream links.
- `system-media-controls`: media keys and the Now Playing information shown by macOS.

### Modified Capabilities

None — this is a new project.

## Impact

- New Cargo project in `~/projects/ytmusic-tray` (this repository).
- External tools installed with Homebrew: `yt-dlp`, `deno` (JS runtime yt-dlp needs for YouTube),
  `opus` (libopus for decoding Premium audio).
- Depends on YouTube's unofficial internal API and on yt-dlp; both can break when Google changes the
  site. Using a third-party client is against YouTube's terms; the owner accepts the account risk.
- Reads the chosen browser's cookie store, which needs Full Disk Access; for a Chromium browser
  also asks macOS Keychain for its cookie key (one system prompt).
