# Tasks

## 1. Release check

- [x] 1.1 `src/update/release.rs`: `parse_release(&serde_json::Value) -> Option<Release>` (version from `tag_name`, zip asset URL limited to the project's download prefix, `html_url`) and `Version` parse/compare; unit tests on a trimmed release JSON fixture, including a missing asset and a foreign URL
- [x] 1.2 `update::check(client) -> Result<Option<Release>, String>` against the GitHub API with the app's User-Agent; ignored live test

## 2. Verify and install

- [x] 2.1 `src/update/signature.rs`: `own_requirement()` and `satisfies(bundle, requirement)`; test that a bundle signed ad hoc fails the running test binary's requirement and that `/System/Applications/Calculator.app` fails `identifier "local.ytmusic-tray"`
- [x] 2.2 `src/update/swap.rs`: `writable(bundle)`, `swap(new, installed)` with `renamex_np(RENAME_SWAP)` through a hidden sibling, `relaunch_after_exit(bundle)`; tests on temp folders
- [x] 2.3 `update::install(release)`: download (64 MB cap) into the private cache folder, `tar` (refuses `..` and links, strips a leading `/`; 64 MB per file) outside the app's grants, signature check, version via `plutil`, swap, relaunch and quit; every failure returns a reason and leaves the installed bundle

## 3. Panel and menu

- [x] 3.1 `Updater` state shared with the UI; checks scheduled on the runtime one minute after launch and every 24 h
- [x] 3.2 Panel line above the player: available with both versions (Download, Not now), installing, failed; Download on a bundle the person does not own opens the release page
- [x] 3.3 Menu: the version as its first line; "Download version X.Y.Z" while an update is offered, which starts it and opens the panel
- [x] 3.4 The menu bar icon becomes `arrow.up.circle.fill` while an update is offered; tooltip and VoiceOver label name the version

## 4. Build and docs

- [x] 4.1 `scripts/bundle.sh --pkg` also packs `dzyga-<version>-arm64.zip` and prints both SHA-256; postinstall hands the bundle to the console user
- [x] 4.2 README: updates, privacy line about the daily GitHub request; install note
- [x] 4.3 Real-files check: the signed 0.1.4 archive replaces a copy of the installed 0.1.3 and a changed bundle is refused (ignored test `the_signed_archive_replaces_a_copy_of_the_installed_app`)
- [x] 4.4 Install the 0.1.4 package: the bundle belongs to the person, and note whether the Keychain asks about Safe Storage again (it did not, with the earlier `chown` postinstall and with the copy-and-move one)
- [x] 4.6 Security review fixes: unpack with `tar` outside the app's grants, a fresh staging folder checked after the swap, the cache folder's parent checked, no `chown` as root in postinstall (copy made by an administrator's own processes), `--pkg` only with the certificate
- [ ] 4.5 The first click from the panel, from 0.1.4 to the next release
