//! Quits, and reopens the moved copy, when the bundle this process runs from disappears from under
//! it because macOS ran it from App Translocation.
//!
//! macOS runs a quarantined app opened where it was unpacked (Downloads, a disk image) from a
//! private read-only mount, `.../AppTranslocation/<uuid>/d/<name>.app`. If the owner then moves the
//! app, for example into Applications as the install note asks, LaunchServices removes that mount
//! (about 23 minutes later, seen on 2026-12-17) while the app goes on running. The code already in
//! memory keeps it alive for a while, but once macOS evicts a code page under memory pressure it
//! has nowhere to read it back from: every thread that touches it faults again and again in the
//! kernel. Seen on 2026-12-18 after a night idle: five threads at 70-85 % of a core each, about
//! 330 000 page faults a second, no system calls, and a menu bar icon whose menu never opens, so
//! the app could not even be quit. Nothing in the app can recover once that has started, so the
//! watch acts as soon as the mount is gone, while the code is still in memory.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

const CHECK_EVERY: Duration = Duration::from_secs(5);

/// Starts the watch when this process runs from App Translocation; does nothing otherwise, since a
/// running app moved on a normal volume keeps its files.
pub fn watch() {
    let Ok(exe) = std::env::current_exe() else { return };
    if !is_translocated(&exe) {
        return;
    }
    let Some(name) = exe.ancestors().nth(3).and_then(Path::file_name).map(OsStr::to_os_string) else { return };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let _ = std::thread::Builder::new().name("bundle-watch".into()).spawn(move || {
        loop {
            std::thread::sleep(CHECK_EVERY);
            if exe.exists() {
                continue;
            }
            if let Some(moved) = moved_copies(&name, home.as_deref()).into_iter().find(|bundle| bundle.is_dir()) {
                let _ = std::process::Command::new("/usr/bin/open").arg("-n").arg(moved).spawn();
            }
            super::quit();
        }
    });
}

/// Whether `exe` runs from the mount macOS translocates quarantined apps into.
fn is_translocated(exe: &Path) -> bool {
    exe.components().any(|part| part.as_os_str() == "AppTranslocation")
}

/// Where a moved bundle called `name` is looked for, in order: Applications, then the owner's own
/// Applications folder.
fn moved_copies(name: &OsStr, home: Option<&Path>) -> Vec<PathBuf> {
    let mut folders = vec![PathBuf::from("/Applications")];
    folders.extend(home.map(|home| home.join("Applications")));
    folders.into_iter().map(|folder| folder.join(name)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_translocated_binary_is_watched() {
        assert!(is_translocated(Path::new(
            "/private/var/folders/pt/xyz/T/AppTranslocation/8AB8D3BE-78EC-4DFE-8E88-87B463844046/d/Дзиґа.app/Contents/MacOS/ytmusic-tray"
        )));
        assert!(!is_translocated(Path::new("/Applications/Дзиґа.app/Contents/MacOS/ytmusic-tray")));
        assert!(!is_translocated(Path::new("/Users/me/Downloads/Дзиґа.app/Contents/MacOS/ytmusic-tray")));
        assert!(!is_translocated(Path::new("/Users/me/ytmusic-tray/target/debug/ytmusic-tray")));
    }

    #[test]
    fn the_moved_copy_is_looked_for_in_applications_first() {
        let name = OsStr::new("Дзиґа.app");
        assert_eq!(
            moved_copies(name, Some(Path::new("/Users/me"))),
            vec![PathBuf::from("/Applications/Дзиґа.app"), PathBuf::from("/Users/me/Applications/Дзиґа.app")]
        );
        assert_eq!(moved_copies(name, None), vec![PathBuf::from("/Applications/Дзиґа.app")]);
    }
}
