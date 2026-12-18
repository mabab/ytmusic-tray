//! Updates offered in the panel and installed with one click, never on their own (OpenSpec change
//! add-self-update). An update is trusted because the owner's key signed it, not because GitHub
//! served it.

mod release;
mod signature;
mod swap;

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use release::MAX_ARCHIVE;
pub use release::{Release, Version};

const FIRST_CHECK: Duration = Duration::from_secs(60);
const CHECK_EVERY: Duration = Duration::from_secs(24 * 3600);
/// No file unpacked from an archive may grow past this, in 512-byte blocks (64 MB).
const MAX_UNPACKED_FILE_BLOCKS: &str = "131072";

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Idle,
    Available(Release),
    Installing(Release),
    Failed(Release, String),
}

#[derive(Clone)]
pub struct Updater {
    state: Arc<Mutex<State>>,
    /// Not now: no offer again until the next launch.
    dismissed: Arc<AtomicBool>,
    wake: Arc<dyn Fn() + Send + Sync>,
    runtime: tokio::runtime::Handle,
    http: reqwest::Client,
}

impl Updater {
    /// Checks a minute after launch and then once a day. A failed check shows nothing.
    pub fn start(runtime: &tokio::runtime::Handle, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("ytmusic-tray/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_default();
        let updater = Self {
            state: Arc::new(Mutex::new(State::Idle)),
            dismissed: Arc::default(),
            wake: Arc::new(wake),
            runtime: runtime.clone(),
            http,
        };
        let checker = updater.clone();
        runtime.spawn(async move {
            tokio::time::sleep(FIRST_CHECK).await;
            loop {
                if let Ok(Some(release)) = latest(&checker.http).await {
                    checker.offer(release);
                }
                tokio::time::sleep(CHECK_EVERY).await;
            }
        });
        updater
    }

    pub fn state(&self) -> State {
        self.state.lock().unwrap().clone()
    }

    fn set(&self, state: State) {
        *self.state.lock().unwrap() = state;
        (self.wake)();
    }

    fn offer(&self, release: Release) {
        if release.version <= Version::current() || self.dismissed.load(Ordering::Relaxed) {
            return;
        }
        let mut state = self.state.lock().unwrap();
        if matches!(*state, State::Idle | State::Available(_)) {
            *state = State::Available(release);
            drop(state);
            (self.wake)();
        }
    }

    pub fn dismiss(&self) {
        self.dismissed.store(true, Ordering::Relaxed);
        self.set(State::Idle);
    }

    /// Installs the offered release, or opens its page when this copy cannot replace itself.
    pub fn install(&self) {
        let release = match self.state() {
            State::Available(release) | State::Failed(release, _) => release,
            State::Idle | State::Installing(_) => return,
        };
        let Some(installed) = own_bundle().filter(|bundle| swap::replaceable(bundle)) else {
            let _ = std::process::Command::new("/usr/bin/open").arg(release.page_url()).spawn();
            return;
        };
        self.set(State::Installing(release.clone()));
        let updater = self.clone();
        self.runtime.spawn(async move {
            let result = match download(&updater.http, &release.archive_url).await {
                Ok(archive) => {
                    let (expected, bundle) = (release.version, installed.clone());
                    tokio::task::spawn_blocking(move || {
                        let requirement = signature::own_requirement()?;
                        let work = work_dir().ok_or("no cache folder")?;
                        install_archive(&archive, expected, Version::current(), &bundle, &work, &|app| signature::satisfies(app, &requirement))
                    })
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
                }
                Err(error) => Err(error),
            };
            match result.and_then(|()| swap::relaunch_after_exit(&installed)) {
                Ok(()) => crate::shell::quit(),
                Err(error) => updater.set(State::Failed(release, error)),
            }
        });
    }
}

async fn latest(http: &reqwest::Client) -> Result<Option<Release>, String> {
    let response = http
        .get(release::latest_url())
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(response.status().to_string());
    }
    let json: serde_json::Value = response.json().await.map_err(|e| e.to_string())?;
    Ok(release::parse_release(&json))
}

async fn download(http: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let mut response = http.get(url).timeout(Duration::from_secs(300)).send().await.map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(response.status().to_string());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if bytes.len() + chunk.len() > MAX_ARCHIVE {
            return Err("the archive is too large".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Unpacks `archive` in the private cache folder and puts the app in it in place of `installed`,
/// if `verify` accepts it and it holds exactly version `expected`, newer than `current`.
fn install_archive(
    archive: &[u8],
    expected: Version,
    current: Version,
    installed: &Path,
    work: &Path,
    verify: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    // The folder around `work` must be this user's own before anything in it is deleted: a link
    // there would point the deletion somewhere the app's Full Disk Access reaches.
    let parent = work.parent().ok_or("no cache folder")?;
    crate::private_fs::create_dir(parent).map_err(|e| e.to_string())?;
    let result = (|| {
        let _ = std::fs::remove_dir_all(work);
        crate::private_fs::create_dir(work).map_err(|e| e.to_string())?;
        let zip = work.join("update.zip");
        crate::private_fs::write(&zip, archive).map_err(|e| e.to_string())?;
        let unpacked = work.join("unpacked");
        crate::private_fs::create_dir(&unpacked).map_err(|e| e.to_string())?;
        // bsdtar refuses entries with `..`, absolute paths and writes through links, which ditto
        // follows; the archive is not verified yet at this point.
        let script = format!("ulimit -f {MAX_UNPACKED_FILE_BLOCKS} && exec /usr/bin/tar -x -f \"$1\" -C \"$2\"");
        let unpack = run("/bin/sh", &[OsStr::new("-c"), OsStr::new(&script), OsStr::new("unpack"), zip.as_os_str(), unpacked.as_os_str()])?;
        if !unpack.success {
            return Err("could not unpack the archive".into());
        }
        let new = unpacked.join(installed.file_name().ok_or("no app name")?);
        if !std::fs::symlink_metadata(&new).is_ok_and(|m| m.is_dir()) {
            return Err("the archive holds no app".into());
        }
        let checked = |app: &Path| -> Result<(), String> {
            verify(app).map_err(|e| format!("the signature does not match ({e})"))?;
            let version = bundle_version(app)?;
            if version != expected || version <= current {
                return Err(format!("the archive holds version {version}"));
            }
            Ok(())
        };
        checked(&new)?;
        // The copy put in place is checked again, so nothing changed between the two steps.
        swap::replace(&new, installed, checked)
    })();
    let _ = std::fs::remove_dir_all(work);
    result
}

/// `CFBundleShortVersionString`, which the bundle's signature seals.
fn bundle_version(bundle: &Path) -> Result<Version, String> {
    let plist = bundle.join("Contents/Info.plist");
    let args = ["-extract", "CFBundleShortVersionString", "raw", "-o", "-"].map(OsStr::new);
    let output = run("/usr/bin/plutil", &[&args[..], &[plist.as_os_str()]].concat())?;
    let text = String::from_utf8_lossy(&output.stdout);
    Version::parse(text.trim()).ok_or_else(|| "the app has no version".into())
}

/// Runs a system tool as its own responsible process, with an empty environment, so the app's Full
/// Disk Access does not reach it while it handles an archive that is not verified yet.
fn run(program: &str, args: &[&OsStr]) -> Result<crate::extract::spawn::Output, String> {
    let args: Vec<OsString> = args.iter().map(|arg| arg.to_os_string()).collect();
    crate::extract::spawn::spawn(Path::new(program), &args, &[])
        .and_then(|child| child.wait_with_output())
        .map_err(|e| e.to_string())
}

fn work_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Library/Caches/ytmusic-tray/update"))
}

fn own_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let bundle = exe.ancestors().nth(3)?;
    (bundle.extension()? == "app").then(|| bundle.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake bundle with an Info.plist of `version`, zipped the way bundle.sh zips the real one.
    fn archive(root: &Path, version: &str) -> Vec<u8> {
        let app = root.join("src/Дзиґа.app");
        std::fs::create_dir_all(app.join("Contents")).unwrap();
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
             <key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>"
        );
        std::fs::write(app.join("Contents/Info.plist"), plist).unwrap();
        let zip = root.join("a.zip");
        let status = std::process::Command::new("/usr/bin/ditto").args(["-c", "-k", "--keepParent"]).arg(&app).arg(&zip).status().unwrap();
        assert!(status.success());
        std::fs::read(zip).unwrap()
    }

    fn installed(root: &Path) -> PathBuf {
        let app = root.join("Applications/Дзиґа.app");
        std::fs::create_dir_all(app.join("Contents")).unwrap();
        std::fs::write(app.join("Contents/Info.plist"), "old").unwrap();
        app
    }

    /// A zip of stored entries `(name, unix mode, bytes)`, written by hand so it can hold what no
    /// archiver would write.
    fn raw_zip(entries: &[(&str, u32, &[u8])]) -> Vec<u8> {
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = !0u32;
            for &byte in bytes {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
                }
            }
            !crc
        }
        let (mut zip, mut central) = (Vec::new(), Vec::new());
        for (name, mode, data) in entries {
            let offset = zip.len() as u32;
            let (crc, size, name_len) = (crc32(data), data.len() as u32, name.len() as u16);
            zip.extend(0x0403_4b50u32.to_le_bytes());
            zip.extend([20u16, 0x0800, 0, 0, 0].iter().flat_map(|v| v.to_le_bytes()));
            zip.extend([crc, size, size].iter().flat_map(|v| v.to_le_bytes()));
            zip.extend([name_len, 0].iter().flat_map(|v| v.to_le_bytes()));
            zip.extend(name.as_bytes());
            zip.extend(*data);
            central.extend(0x0201_4b50u32.to_le_bytes());
            central.extend([0x031Eu16, 20, 0x0800, 0, 0, 0].iter().flat_map(|v| v.to_le_bytes()));
            central.extend([crc, size, size].iter().flat_map(|v| v.to_le_bytes()));
            central.extend([name_len, 0, 0, 0, 0].iter().flat_map(|v| v.to_le_bytes()));
            central.extend([mode << 16, offset].iter().flat_map(|v| v.to_le_bytes()));
            central.extend(name.as_bytes());
        }
        let (central_offset, central_size, count) = (zip.len() as u32, central.len() as u32, entries.len() as u16);
        zip.extend(central);
        zip.extend(0x0605_4b50u32.to_le_bytes());
        zip.extend([0u16, 0, count, count].iter().flat_map(|v| v.to_le_bytes()));
        zip.extend([central_size, central_offset].iter().flat_map(|v| v.to_le_bytes()));
        zip.extend(0u16.to_le_bytes());
        zip
    }

    fn plist(app: &Path) -> String {
        std::fs::read_to_string(app.join("Contents/Info.plist")).unwrap()
    }

    #[tokio::test]
    #[ignore = "uses the network; run with --ignored"]
    async fn live_latest_release_is_read() {
        let http = reqwest::Client::builder().user_agent("ytmusic-tray-test").build().unwrap();
        let release = latest(&http).await.unwrap();
        if let Some(release) = release {
            assert!(release.version >= Version(0, 1, 4), "{release:?}");
        }
    }

    /// The whole install on real files: the signed archive `scripts/bundle.sh --pkg` packed, put in
    /// place of a copy of the installed (older) app, checked against the build's own requirement.
    #[test]
    #[ignore = "needs `scripts/bundle.sh --pkg` and an older Дзиґа in /Applications; run with --ignored"]
    fn the_signed_archive_replaces_a_copy_of_the_installed_app() {
        let root = env!("CARGO_MANIFEST_DIR");
        let version = Version::current();
        let archive = std::fs::read(format!("{root}/target/dzyga-{version}-arm64.zip")).unwrap();
        let shown = std::process::Command::new("/usr/bin/codesign").args(["-d", "-r-"]).arg(format!("{root}/target/Дзиґа.app")).output().unwrap();
        let text = String::from_utf8_lossy(&shown.stdout).into_owned() + &String::from_utf8_lossy(&shown.stderr);
        let requirement: security_framework::os::macos::code_signing::SecRequirement =
            text.lines().find_map(|line| line.strip_prefix("designated => ")).unwrap().parse().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let installed = dir.path().join("Дзиґа.app");
        assert!(std::process::Command::new("/usr/bin/ditto").arg("/Applications/Дзиґа.app").arg(&installed).status().unwrap().success());
        let older = bundle_version(&installed).unwrap();
        assert!(older < version);
        let verify = |app: &Path| signature::satisfies(app, &requirement);
        install_archive(&archive, version, older, &installed, &dir.path().join("work"), &verify).unwrap();
        assert_eq!(bundle_version(&installed).unwrap(), version);
        assert!(verify(&installed).is_ok());

        let tampered = dir.path().join("tampered/Дзиґа.app");
        assert!(std::process::Command::new("/usr/bin/ditto").arg(&installed).arg(&tampered).status().unwrap().success());
        std::fs::write(tampered.join("Contents/Resources/extra"), b"x").unwrap();
        assert!(verify(&tampered).is_err(), "a changed bundle no longer meets the requirement");
    }

    #[test]
    fn a_verified_newer_archive_replaces_the_app() {
        let root = tempfile::tempdir().unwrap();
        let app = installed(root.path());
        install_archive(&archive(root.path(), "0.1.4"), Version(0, 1, 4), Version(0, 1, 3), &app, &root.path().join("work"), &|_| Ok(())).unwrap();
        assert!(plist(&app).contains("0.1.4"));
    }

    #[test]
    fn a_forged_old_or_mislabelled_archive_changes_nothing() {
        let root = tempfile::tempdir().unwrap();
        let app = installed(root.path());
        let newer = archive(root.path(), "0.1.4");
        let forged = install_archive(&newer, Version(0, 1, 4), Version(0, 1, 3), &app, &root.path().join("work"), &|_| Err("another signer".into()));
        assert!(forged.unwrap_err().contains("signature"));
        assert!(install_archive(&newer, Version(0, 1, 5), Version(0, 1, 3), &app, &root.path().join("work"), &|_| Ok(())).is_err(), "not the release's version");
        assert!(install_archive(&newer, Version(0, 1, 4), Version(0, 1, 4), &app, &root.path().join("work"), &|_| Ok(())).is_err(), "not newer");
        assert!(install_archive(b"not a zip", Version(0, 1, 4), Version(0, 1, 3), &app, &root.path().join("work"), &|_| Ok(())).is_err());
        assert_eq!(plist(&app), "old");
    }

    #[test]
    fn an_archive_that_writes_outside_its_folder_writes_nothing() {
        let root = tempfile::tempdir().unwrap();
        let app = installed(root.path());
        let info = b"<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleShortVersionString</key><string>0.1.4</string></dict></plist>";
        let target = root.path().join("target");
        std::fs::create_dir(&target).unwrap();
        let link_to = target.to_str().unwrap().as_bytes();
        let escapes = [
            raw_zip(&[("Дзиґа.app/Contents/Info.plist", 0o100644, info), ("Дзиґа.app/../../../escaped", 0o100644, b"x")]),
            raw_zip(&[("Дзиґа.app/Contents/Info.plist", 0o100644, info), ("Дзиґа.app/link", 0o120777, link_to), ("Дзиґа.app/link/escaped", 0o100644, b"x")]),
            raw_zip(&[("/tmp/escaped-absolute-ytmusic-tray", 0o100644, b"x")]),
        ];
        for zip in escapes {
            assert!(install_archive(&zip, Version(0, 1, 4), Version(0, 1, 3), &app, &root.path().join("cache/work"), &|_| Ok(())).is_err());
        }
        assert!(!root.path().join("escaped").exists());
        assert!(!target.join("escaped").exists());
        assert!(!Path::new("/tmp/escaped-absolute-ytmusic-tray").exists());
        assert_eq!(plist(&app), "old");
    }

    #[test]
    fn a_linked_cache_folder_is_left_alone() {
        let root = tempfile::tempdir().unwrap();
        let app = installed(root.path());
        let protected = root.path().join("protected");
        std::fs::create_dir_all(protected.join("work")).unwrap();
        std::fs::write(protected.join("work/keep"), b"keep").unwrap();
        std::os::unix::fs::symlink(&protected, root.path().join("cache")).unwrap();
        let zip = archive(root.path(), "0.1.4");
        assert!(install_archive(&zip, Version(0, 1, 4), Version(0, 1, 3), &app, &root.path().join("cache/work"), &|_| Ok(())).is_err());
        assert_eq!(std::fs::read(protected.join("work/keep")).unwrap(), b"keep");
    }
}
