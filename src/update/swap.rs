//! Puts a new bundle in place of the installed one in a single step, and starts it once this
//! process has exited.

use std::ffi::{CString, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The person can replace `bundle` themselves: it is a real folder of theirs, not a link, and its
/// folder lets them rename entries. An installer before 0.1.4 left it to root.
pub fn replaceable(bundle: &Path) -> bool {
    let Some(parent) = bundle.parent() else { return false };
    let Ok(meta) = std::fs::symlink_metadata(bundle) else { return false };
    // SAFETY: getuid cannot fail; access only reads the path.
    let uid = unsafe { libc::getuid() };
    let Ok(parent) = CString::new(parent.as_os_str().as_bytes()) else { return false };
    meta.is_dir() && meta.uid() == uid && unsafe { libc::access(parent.as_ptr(), libc::W_OK) } == 0
}

/// Copies `new` next to `installed`, has `check` look at that copy, then exchanges the two in one
/// rename. The old bundle, left at the copy's place, is deleted. On any error `installed` is as it
/// was.
pub fn replace(new: &Path, installed: &Path, check: impl Fn(&Path) -> Result<(), String>) -> Result<(), String> {
    let staged = sibling(installed).ok_or("no folder around the app")?;
    let _ = std::fs::remove_dir_all(&staged);
    let copied = std::process::Command::new("/usr/bin/ditto")
        .arg(new)
        .arg(&staged)
        .status()
        .map_err(|e| e.to_string())?;
    if !copied.success() {
        let _ = std::fs::remove_dir_all(&staged);
        return Err("could not copy the new version".into());
    }
    if let Err(error) = check(&staged).and_then(|()| exchange(&staged, installed)) {
        let _ = std::fs::remove_dir_all(&staged);
        return Err(error);
    }
    let _ = std::fs::remove_dir_all(&staged);
    Ok(())
}

/// `.<name>.update` beside the bundle: on the same volume, so the exchange is a rename.
fn sibling(bundle: &Path) -> Option<PathBuf> {
    let mut name = OsString::from(".");
    name.push(bundle.file_name()?);
    name.push(".update");
    Some(bundle.parent()?.join(name))
}

fn exchange(a: &Path, b: &Path) -> Result<(), String> {
    let a = CString::new(a.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    let b = CString::new(b.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    // SAFETY: both are NUL-terminated paths that live through the call.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

/// A shell that waits for this process to end and then opens `bundle`, so the new version starts
/// as the only copy.
pub fn relaunch_after_exit(bundle: &Path) -> Result<(), String> {
    let script = "while /bin/kill -0 \"$1\" 2>/dev/null; do /bin/sleep 0.2; done; exec /usr/bin/open \"$2\"";
    std::process::Command::new("/bin/sh")
        .args(["-c", script, "relaunch"])
        .arg(std::process::id().to_string())
        .arg(bundle)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(root: &Path, name: &str, marker: &str) -> PathBuf {
        let path = root.join(name);
        std::fs::create_dir_all(path.join("Contents")).unwrap();
        std::fs::write(path.join("Contents/marker"), marker).unwrap();
        path
    }

    fn marker(bundle: &Path) -> String {
        std::fs::read_to_string(bundle.join("Contents/marker")).unwrap()
    }

    #[test]
    fn the_new_bundle_takes_the_old_ones_place() {
        let root = tempfile::tempdir().unwrap();
        let installed = bundle(root.path(), "Дзиґа.app", "old");
        let new = bundle(root.path(), "download/Дзиґа.app", "new");
        replace(&new, &installed, |staged| {
            assert_eq!(marker(staged), "new");
            Ok(())
        })
        .unwrap();
        assert_eq!(marker(&installed), "new");
        assert!(!sibling(&installed).unwrap().exists(), "the old bundle is gone");
    }

    #[test]
    fn a_failed_check_leaves_the_installed_bundle() {
        let root = tempfile::tempdir().unwrap();
        let installed = bundle(root.path(), "Дзиґа.app", "old");
        let new = bundle(root.path(), "download/Дзиґа.app", "new");
        assert!(replace(&new, &installed, |_| Err("forged".into())).is_err());
        assert_eq!(marker(&installed), "old");
        assert!(!sibling(&installed).unwrap().exists());
    }

    #[test]
    fn only_a_real_folder_of_ones_own_is_replaceable() {
        let root = tempfile::tempdir().unwrap();
        let installed = bundle(root.path(), "Дзиґа.app", "old");
        assert!(replaceable(&installed));
        let link = root.path().join("Link.app");
        std::os::unix::fs::symlink(&installed, &link).unwrap();
        assert!(!replaceable(&link));
        assert!(!replaceable(Path::new("/System/Applications/Calculator.app")));
    }
}
