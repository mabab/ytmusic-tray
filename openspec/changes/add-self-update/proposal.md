# Proposal

## Why

Every new version means downloading an installer by hand, checking its SHA-256, clicking through
Installer and typing an administrator password. Fixes such as the SQLite one in 0.1.3 reach people
late or never. The owner wants the app to offer an update itself and install it with one click,
without ever updating silently.

## What Changes

- Once a minute after launch and then once a day, the app asks GitHub for the latest release and
  compares its version with its own. A failed check stays silent.
- The menu always shows the app's name and version. When a newer version exists, the menu bar
  icon turns into an arrow up, the panel names both versions with Download and Not now, and the
  menu shows "Download version X.Y.Z". No notification. Not now hides it until the next launch.
- Update downloads the release's app archive, accepts it only if it satisfies the running app's own
  code-signing requirement (same certificate, same identifier) and is newer, then swaps it in place
  atomically and relaunches. Any failure leaves the installed version untouched and says why.
- When the installed bundle is not the person's own (installed as root by an older installer), the
  app opens the release page instead.
- `scripts/bundle.sh --pkg` also packs `dzyga-<version>-arm64.zip` and prints both checksums; the
  installer hands the installed bundle to the person at the Mac, so later updates need no password.

## Capabilities

### New Capabilities
- `app-update`: finding a newer release, offering it, verifying and installing it with one click.

### Modified Capabilities

## Impact

- New module `src/update/` (release check, signature check, swap and relaunch); panel and menu
  changes in `src/ui/mod.rs` and `src/shell/mod.rs`.
- `scripts/bundle.sh`: the zip; postinstall gives an administrator their own copy of the bundle;
  `--pkg` refuses to build without the signing certificate.
- Releases carry two assets: the `.pkg` for a first install, the `.zip` for updates.
- No new crates: `reqwest`, `security-framework` and `libc` are already there; unpacking uses the
  system `tar`, copying `ditto`, reading the version `plutil`, all outside the app's grants.
- Privacy: one request a day to api.github.com, carrying the IP address and the app's name and
  version in the User-Agent.
