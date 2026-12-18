<div align="center">

<img src="assets/icon-256.png" width="144" alt="Дзиґа icon">

# Дзиґа

**A small, fast YouTube Music player that lives in the macOS menu bar.**

*«Дзиґа» (dzyga) is Ukrainian for a spinning top.*

![macOS 13+](https://img.shields.io/badge/macOS-13%2B-black?logo=apple)
![Apple Silicon](https://img.shields.io/badge/Apple%20Silicon-arm64-555)
![Rust](https://img.shields.io/badge/Rust-native-b7410e?logo=rust)
![License: MIT](https://img.shields.io/badge/license-MIT-blue)
[![Latest release](https://img.shields.io/github/v/release/mabab/ytmusic-tray?color=ec4899)](https://github.com/mabab/ytmusic-tray/releases/latest)

[Download](https://github.com/mabab/ytmusic-tray/releases/latest) ·
[Install](#install) ·
[How it works](#how-it-works) ·
[Build from source](#build-from-source)

<br>

<img src="docs/screenshots/playlists.png" width="250" alt="Playlists: generated for you, library and mixes">
<img src="docs/screenshots/likes.png" width="250" alt="Liked songs">
<img src="docs/screenshots/queue.png" width="250" alt="Queue">

<sub>Screenshots from the built-in demo mode: invented songs, drawn covers.</sub>

</div>

## Your data

Дзиґа collects nothing. There is no account, no server of its own, no analytics, telemetry or crash
reports. It talks to YouTube Music and Google's servers the way the website does, and to GitHub at
launch and once a day to look for a newer version (and to download it when you click Download);
nothing else leaves your Mac.

Full Disk Access and, for Chromium browsers, the Keychain permission are needed for one thing only:
to get your YouTube cookies from the browser you chose, so the app is signed in as you. It keeps
only those; no other site's cookies and no other data are kept or sent anywhere. (Safari stores all
cookies in one file, which the app reads and filters; Firefox's `profiles.ini` tells it which
profile to use.) Details are under [Privacy and security](#privacy-and-security).

## Features

- **Menu bar only.** Click the icon, a panel drops down; click away and it hides. The icon shows
  whether music plays (pause while it does, play otherwise); right-click it for the menu with
  what the app uses (processor and memory), Play or Pause and Quit. No Dock icon, no window to manage.
- **Player always in view.** The current track, its controls, the progress and the volume stay at
  the top with the tabs; only the list below scrolls. The playing track spins as a record.
- **Native and light.** Rust and egui, no Electron and no web engine, so it opens instantly. While
  music plays with the panel closed it uses well under 1% of a CPU core; nothing moves or redraws
  unless you look at it.
- **No separate login.** It uses the YouTube session of the browser you choose: Chrome, Safari,
  Firefox, Arc, Brave, Edge, Vivaldi or Opera. YouTube Premium included.
- **Your library.** Playlists, liked songs, podcasts and the mixes from the YouTube Music home page.
- **Search** for songs and play them right away.
- **Generated for you.** Three playlists of songs you have not liked yet, similar to the ones you
  have.
- **No gaps.** Links for the next tracks are prepared ahead, so one song flows into the next.
- **Radio** keeps playing similar songs after the last track of the queue.
- **Media keys** and the macOS Now Playing widget.
- **Ukrainian or English.** The interface is in Ukrainian when Ukrainian comes first among the
  languages set in macOS (or chosen for the app in System Settings, General, Language & Region),
  in English otherwise. Library and home texts from YouTube follow the same language.
- **Accessible.** Every control is named for VoiceOver, the icon-only tabs included (their names
  also show on hover); Tab and the arrow keys move through the panel, Space plays or pauses, Esc
  closes it and Cmd+F opens the search. With "Reduce transparency" or "Increase contrast" turned on
  in macOS, the panel uses a solid background. Text and buttons are sized and colored to stay
  readable. With "Reduce motion" the record of the playing track does not spin.

## Install

You need an Apple Silicon Mac with macOS 13 or later, one of those browsers signed in to YouTube, and
[Homebrew](https://brew.sh).

1. Install the two tools the player relies on:

   ```bash
   brew install yt-dlp deno
   ```

2. Download `dzyga-<version>-arm64.pkg` from the
   [latest release](https://github.com/mabab/ytmusic-tray/releases/latest). Before opening it,
   check that `shasum -a 256 ~/Downloads/dzyga-*.pkg` prints the SHA-256 given in the release
   notes: the installer runs its scripts as an administrator. Then open it. macOS
   warns that it cannot check the developer, because the installer is not signed with an Apple
   certificate: click Done, then System Settings → Privacy & Security → **Open Anyway**. The
   installer puts the app into Applications and starts it; a running older copy is quit first.
3. The app opens its panel by itself and asks which browser you are signed in to YouTube in.
4. The app needs Full Disk Access only to read the browser's YouTube cookies: macOS lets no app
   read another app's data without it, and no app can ask for it with a prompt. Click **Open Settings** (**Відкрити налаштування**) and drag the app's icon from
   the panel into the Full Disk Access list. The app notices the grant within seconds and goes on.
5. For Chrome and the other Chromium browsers macOS then asks whether Дзиґа may use the browser's
   "… Safe Storage" key in the Keychain, which those browsers encrypt their cookies with: choose
   **Always Allow**. Safari and Firefox need no such
   step.

**Choose another browser** (**Вибрати інший браузер**) in the right-click menu starts over.

**Updates.** Once a day the app looks for a newer release on GitHub. When there is one, the menu bar icon
turns into an arrow up, the panel names the new and the installed version with **Завантажити** /
**Download** (or **Не зараз** / **Not now** until the next launch), and the right-click menu, whose
first line always shows the installed version, gets **Download version X.Y.Z**. Nothing installs
without that click. The app takes the
new version only if it was signed with the same certificate as the one running, so neither GitHub
nor the network can slip in another program; then it swaps itself in place and restarts, without a
password. This needs the app to be yours: the 0.1.4 package gives it to you if you are an
administrator of the Mac. A copy installed by an older package, or by someone without
administrator rights, belongs to root: Download opens the release page instead.
The installer shows the same steps in Ukrainian. If songs stop playing one
day, `brew upgrade yt-dlp` usually fixes it.

## How it works

```
browser cookies ──► YouTube Music (InnerTube API) ──► your library, mixes, search
                                  │
                          yt-dlp stream link ──► ranged download ──► decoder ──► speakers
```

- The YouTube session is read from the chosen browser's cookie store, in the app's own process:
  Chromium's encrypted SQLite database, Firefox's `cookies.sqlite`, or Safari's
  `Cookies.binarycookies`.
- Lists come from the same InnerTube API the YouTube Music website uses.
- yt-dlp turns a video id into an audio stream link (Opus or AAC). The app downloads it in ranges
  and decodes it with symphonia and libopus.

## Privacy and security

- **Nothing is collected.** No analytics, telemetry, crash reports or server of the app's own; the
  only connections are to YouTube Music and Google (lists, streams, covers) and the update check
  on GitHub.
- **Only YouTube cookies** are read from the browser. A Chromium browser's "… Safe Storage"
  password is read in-process through Security.framework, so a Keychain "Always Allow" trusts this
  app and no shared helper. Of the browser's data, only the choice of browser is saved.
- **The session stays in memory.** yt-dlp gets it through a 0600 file in a private 0700 folder
  under `$TMPDIR`, deleted when yt-dlp exits. Quit stops running yt-dlp processes and deletes the
  files, and the next start deletes what a crash left. Logs and errors never carry cookie values.
- **Full Disk Access stays with the app.** yt-dlp is started as a process macOS holds responsible
  for itself, so neither it nor the deno it runs gets the app's grant. This relies on a macOS
  function outside the public SDK; should a future macOS drop it, yt-dlp starts as before and
  shares the grant.
- **yt-dlp is locked down.** It runs from a path owned by you or root and writable by nobody else,
  with `--ignore-config --no-plugin-dirs` and a cleared environment. Video ids and stream links are
  checked before use.
- **A request to GitHub at launch and once a day** asks for the latest release; it carries your IP
  address and the app's name and version, nothing else. An update is installed only after you click Download and only
  if the same certificate signed it.
- **Hardened runtime.** Nothing can be injected into the process that holds Full Disk Access.
  Files the app writes are readable by you only.
- **What stays on disk:** the likes journal and the generated playlists in
  `~/Library/Application Support/ytmusic-tray`, and cached covers in `~/Library/Caches/ytmusic-tray`
  (dropped after 30 days unseen).
- **Sanitized test data.** Fixtures captured from a real account go through
  `scripts/trim_fixture.py --sanitize`: ids become placeholders and every free-text or opaque field
  becomes `Text N`.

## Build from source

Requirements: Rust stable (`rustup`) and

```bash
brew install yt-dlp deno opus
```

`yt-dlp` and `deno` are needed at run time, `opus` only to build (it is linked statically).

```bash
cargo run --release   # run from the terminal
cargo test            # offline tests against sanitized fixtures
```

Run from a terminal, the app reads the browser's data with the terminal's own permission. Useful
switches:

| Variable | Effect |
| --- | --- |
| `YTMUSIC_TRACE=1` | Prints timings of link preparation, loading and track ends to stderr: counts and durations only, never titles or cookies. |
| `YTMUSIC_NO_BLUR=1` | Turns off the translucent panel background. |
| `YTMUSIC_LANG=uk\|en` | Interface language instead of the one set in macOS; for screenshots in either language. |
| `YTMUSIC_DEMO=<tab>` | Debug builds only: demo mode with invented data, no browser data and no network. Tabs: `playlists`, `queue`, `likes`, `podcasts`. |

Tests marked `#[ignore]` talk to YouTube with the session of the chosen browser (Chrome if none;
`YTMUSIC_BROWSER=safari` and the like for `live_browser_has_youtube_session`); run one by name with
`cargo test <name> -- --ignored`.

### The app bundle

```bash
scripts/make-signing-cert.sh  # once per Mac: a local code signing certificate
scripts/bundle.sh             # target/Дзиґа.app
scripts/bundle.sh --install   # and copy it to ~/Applications
scripts/bundle.sh --pkg       # and build the installer target/dzyga-<version>-arm64.pkg
```

`make-signing-cert.sh` creates a self-signed certificate, "ytmusic-tray local signing". Whoever can
sign with its key can make code that the app's grants trust, so the key cannot be exported and
lives in its own keychain, `ytmusic-tray-signing.keychain-db`, with its own password: macOS asks
for it at every build, and `bundle.sh` locks the keychain right after signing. Signed with it, the
app keeps Full Disk Access and the Keychain grant across rebuilds. Without it the signature is
ad-hoc, and both grants have to be given again after each rebuild. The binary is built with the
builder's home folder removed from it.

`make-signing-cert.sh --replace` retires the key for a new one and moves the old keychain aside;
delete it with `security delete-keychain` once the new build is installed, since whoever can sign
with the old key can still make updates that old copies accept. Builds signed with the old key,
released ones included, do not meet the new builds' requirement, so grants given to builds on the
new key do not reach them. Grants given earlier can stay behind: in Keychain Access, open the
browser's "… Safe Storage" item, Access Control, and remove the older Дзиґа entry. Everyone gives
Full Disk Access and the Keychain item again, and installs the next release with its installer:
copies on the old key refuse an update signed with the new one. The key was replaced in 0.1.5, because 0.1.0 and 0.1.1 still
started yt-dlp as part of the app.

The icon is drawn by `scripts/make-icon.py` (needs Pillow). The screenshots come from the demo
mode:

```bash
for tab in playlists queue likes podcasts; do
  YTMUSIC_LANG=uk YTMUSIC_NO_BLUR=1 YTMUSIC_DEMO=$tab YTMUSIC_DEMO_SHOT=docs/screenshots/$tab.png cargo run
done
```

## When YouTube changes

- **Songs stop playing or links are refused:** `brew upgrade yt-dlp`.
- **Lists come back empty or fail to parse:** the InnerTube responses changed. See what they look
  like now with the `live_diagnose_*` tests in `src/ytm/client.rs`, fix the parser in
  `src/ytm/parse.rs`, and refresh its fixtures with the `capture_*` tests. They write sanitized
  copies to `tests/fixtures/`:

  ```bash
  cargo test capture_home_fixtures -- --ignored
  ```

The design and its decisions are in
[`openspec/changes/add-tray-player/`](openspec/changes/add-tray-player/).

## License

[MIT](LICENSE).

## Disclaimer

Дзиґа is an unofficial client, not affiliated with or endorsed by Google or YouTube. It uses your
own account, which Google could in theory notice; use it at your own discretion.
