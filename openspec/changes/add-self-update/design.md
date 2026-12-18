# Design

## Context

The app is signed with a self-signed certificate (design D12 of add-tray-player); its designated
requirement is `identifier "local.ytmusic-tray" and certificate leaf = H"…"`. Full Disk Access and
the Keychain grant follow that requirement. Releases are published on GitHub as `.pkg` installers.
Installer puts the bundle into /Applications owned by root, so the app cannot replace itself.

## Goals / Non-Goals

Goals: an update offered in the app and installed with one click, with no password, accepted only
when signed by the owner's own certificate.

Non-goals: silent updates, skipping a version, delta updates, rollback beyond "the old version stays
when anything fails", updating copies installed by older installers in place.

## Decisions

### U1. The release check
`GET https://api.github.com/repos/mabab/ytmusic-tray/releases/latest` with a User-Agent of
`ytmusic-tray/<version>`, one minute after launch and then every 24 hours, on the app's tokio
runtime. The tag `vX.Y.Z` is compared numerically with `CARGO_PKG_VERSION`. The archive is the asset
named `dzyga-X.Y.Z-arm64.zip`, accepted only from
`https://github.com/mabab/ytmusic-tray/releases/download/`. Errors are dropped: no network must not
nag. Rejected: Sparkle, which needs an Objective-C framework, a second signing key, and with a
`.pkg` always asks for a password.

### U2. Trust comes from the signature, not from GitHub
The downloaded app is checked with `SecStaticCodeCheckValidity` against the running app's own
designated requirement (`SecCodeCopySelf` + `SecCodeCopyDesignatedRequirement`), with strict
validation, nested code, all architectures and restricted symlinks. Someone who controls the GitHub
account or the network still cannot pass an update without the signing key. Its
`CFBundleShortVersionString`, sealed by that signature, must equal the release's version and be
newer than the running one, so an old signed release cannot be replayed as a downgrade. An ad-hoc
build has a cdhash requirement that no other build meets, so it never updates itself.

### U3. Install by atomic swap
The archive (capped at 64 MB) goes into `~/Library/Caches/ytmusic-tray/update/` (0700, refused if
it or the folder around it is a link or not the person's) and is unpacked with the system `tar`
(bsdtar), which refuses entries with `..` and writes through links and strips a leading `/`; `ditto -x -k`
was tried and writes a `../` entry outside its folder. No unpacked file may pass 64 MB. It is then
checked (U2), copied with `ditto` into a folder this step creates itself next to the installed
bundle (`.<name>.update-<random>`, exclusive `mkdir`) and exchanged with the bundle by
`renamex_np(RENAME_SWAP)`. /Applications is writable by every administrator, so the folder's
device and inode are read through a descriptor right after it is made, with its owner and mode
0700 checked, and after the exchange the installed bundle must be that very folder; one swapped in
after the check is exchanged back out. A process of the same person could still change the bundle
at any time; a changed bundle then fails its designated requirement and loses its grants (U4).
The old bundle, now at the staging path, is deleted. `tar`, `ditto` and
`plutil` run as their own responsible processes with an empty environment (the yt-dlp spawn), so
the app's Full Disk Access does not reach them while they handle an archive not yet verified. A detached `/bin/sh` waits for this process to exit and runs `open` on the bundle; the
app then quits through its usual path. The swap needs the parent folder writable and the bundle
owned by the person; otherwise the app opens the release page. The download carries no quarantine
flag (only browsers and LaunchServices-aware apps set it), so the new copy is not translocated.

### U4. Installer hands the bundle over
When the person at the Mac is an administrator, postinstall has their own processes copy the
bundle (`mktemp -d` and `ditto` through `sudo -u`), deletes the root-owned one and has them move the
copy into its place. Root never runs `chown`: /Applications is writable by every administrator, so
between Installer and postinstall a program could put a folder of hard links to system files at the
bundle's path, and `chown -R` would hand those files over. A copy made by the person holds nothing
they could not read already. Root still deletes the old bundle by its path; a program with
administrator rights could move another root-owned folder there first and have it deleted. That
destroys files but gives no rights, and such a program can already delete /Applications entries.
A leftover copy is deleted by the person's processes, and only while the app is in place. A
standard user keeps the root-owned bundle: they cannot write
/Applications, so they could not replace it anyway, and Download opens the release page.

A user-owned bundle can be changed by any program the person runs, but a changed bundle no longer
satisfies its designated requirement, so neither Full Disk Access nor the Keychain grant would trust
it. This is how apps dragged into Applications are owned.

### U5. Shown in the panel, reached from the menu
`update::Updater` keeps the state (`Idle`, `Available`, `Installing`, `Failed`) behind a mutex and
wakes the UI. The panel draws a line above the player while an update is available, installing or
failed. The panel line names both versions ("Version 0.1.5 is available, you have 0.1.4") with Download and
Not now. The menu's first line is always the app's name and version; while an update is offered a
"Download version X.Y.Z" item under it starts the update and opens the panel to show it. The menu
bar icon turns into the system symbol `arrow.up.circle.fill` until the update is installed or put
off, in place of play or pause; the tooltip and VoiceOver label name the version and still say
what plays. Rejected: a macOS notification, which needs a permission prompt and interrupts; a dot
on the play symbol, which the owner found too quiet.

## Risks / Trade-offs

- [The Keychain may ask about the browser's Safe Storage key again after each new build] → measured
  during implementation; documented in the README if so. Only a Developer ID would avoid it.
- [GitHub API rate limit, 60 requests an hour per IP] → one request a day.
- [`responsibility`-style private APIs] → the disclaim of yt-dlp's spawn is reused, looked up at
  run time; without it the tools run as before. `renamex_np` is public.
- [Builds from before 0.1.2 started yt-dlp with the app's responsibility] → if one signed with the
  same certificate is run again, it can lend Full Disk Access to a replaced yt-dlp. Only a new
  certificate ends that; it would make everyone grant access again.
- [A release built without the certificate] → `bundle.sh --pkg` refuses to build one.
