//! Puts a new bundle in place of the installed one in a single step, and starts it once this
//! process has exited.

use std::ffi::{CString, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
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

/// Copies `new` into a fresh folder next to `installed`, has `check` look at that copy, then
/// exchanges the two in one rename. The old bundle, left at the copy's place, is deleted. On any
/// error `installed` is as it was.
///
/// The folder around an app may be writable by every administrator (/Applications is), so the
/// copy goes into a folder this call creates itself, and after the exchange the installed bundle
/// must be that very folder; one swapped in after `check` is put back out.
pub fn replace(new: &Path, installed: &Path, check: impl Fn(&Path) -> Result<(), String>) -> Result<(), String> {
    let staged = create_staging(installed)?;
    let result = (|| {
        let created = own_private_folder(&staged)?;
        let copied = super::run("/usr/bin/ditto", &[new.as_os_str(), staged.as_os_str()])?;
        if !copied.success {
            return Err("could not copy the new version".into());
        }
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
        check(&staged)?;
        exchange(&staged, installed)?;
        if identity(installed).ok() != Some(created) {
            let _ = exchange(&staged, installed);
            return Err("the new version was changed while it was being installed".into());
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&staged);
    result
}

/// A new folder `.<name>.update-<random>` beside the bundle, made by this call alone: on the same
/// volume, so the exchange is a rename.
fn create_staging(bundle: &Path) -> Result<PathBuf, String> {
    use std::hash::{BuildHasher, Hasher};
    let parent = bundle.parent().ok_or("no folder around the app")?;
    let name = bundle.file_name().ok_or("no app name")?;
    for _ in 0..8 {
        let random = std::collections::hash_map::RandomState::new().build_hasher().finish();
        let mut staged = OsString::from(".");
        staged.push(name);
        staged.push(format!(".update-{random:016x}"));
        let staged = parent.join(staged);
        match std::fs::DirBuilder::new().mode(0o700).create(&staged) {
            Ok(()) => return Ok(staged),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("could not make a folder for the new version".into())
}

/// The device and inode of `path`, read through a descriptor that refuses a link, and only if it is
/// still the private folder `create_staging` made: this user's, mode 0700.
fn own_private_folder(path: &Path) -> Result<(u64, u64), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let folder = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|e| e.to_string())?;
    let meta = folder.metadata().map_err(|e| e.to_string())?;
    // SAFETY: getuid has no preconditions and cannot fail.
    if meta.uid() != unsafe { libc::getuid() } || meta.mode() & 0o777 != 0o700 {
        return Err("the folder for the new version is not this app's".into());
    }
    Ok((meta.dev() as u64, meta.ino()))
}

/// The device and inode of a real folder, never of what a link points to.
fn identity(path: &Path) -> Result<(u64, u64), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_dir() {
        return Err("not a folder".into());
    }
    Ok((meta.dev() as u64, meta.ino()))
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

    fn entries(dir: &Path) -> Vec<OsString> {
        let mut names: Vec<OsString> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        names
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
        assert_eq!(entries(root.path()), ["download", "Дзиґа.app"].map(OsString::from), "the old bundle is gone");
    }

    #[test]
    fn a_failed_check_leaves_the_installed_bundle() {
        let root = tempfile::tempdir().unwrap();
        let installed = bundle(root.path(), "Дзиґа.app", "old");
        let new = bundle(root.path(), "download/Дзиґа.app", "new");
        assert!(replace(&new, &installed, |_| Err("forged".into())).is_err());
        assert_eq!(marker(&installed), "old");
        assert_eq!(entries(root.path()), ["download", "Дзиґа.app"].map(OsString::from));
    }

    #[test]
    fn a_copy_swapped_in_after_the_check_is_put_back_out() {
        let root = tempfile::tempdir().unwrap();
        let installed = bundle(root.path(), "Дзиґа.app", "old");
        let new = bundle(root.path(), "download/Дзиґа.app", "new");
        let moved = root.path().join("moved");
        let result = replace(&new, &installed, |staged| {
            std::fs::rename(staged, &moved).unwrap();
            std::fs::create_dir_all(staged.join("Contents")).unwrap();
            std::fs::write(staged.join("Contents/marker"), "substitute").unwrap();
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(marker(&installed), "old");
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
