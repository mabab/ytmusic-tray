//! Files and folders readable by this user only: the likes journal, generated playlists and the
//! thumbnail cache hold listening history.

use std::fs::{DirBuilder, File, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

/// Creates `dir` and missing parents with mode 0700, and tightens an existing `dir` to 0700. The
/// app holds Full Disk Access, so `dir` must be a real folder of this user, not a link another
/// program planted to point it somewhere protected.
pub fn create_dir(dir: &Path) -> std::io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let meta = std::fs::symlink_metadata(dir)?;
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    if !meta.is_dir() || meta.uid() != uid {
        return Err(std::io::Error::other("not a private folder of this user"));
    }
    std::fs::set_permissions(dir, Permissions::from_mode(0o700))
}

fn open(path: &Path, options: &mut OpenOptions) -> std::io::Result<File> {
    if let Some(dir) = path.parent() {
        create_dir(dir)?;
    }
    // A link in place of the file is refused rather than followed.
    let file = options.mode(0o600).custom_flags(libc::O_NOFOLLOW).open(path)?;
    file.set_permissions(Permissions::from_mode(0o600))?;
    Ok(file)
}

pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    open(path, OpenOptions::new().create(true).write(true).truncate(true))?.write_all(bytes)
}

pub fn append(path: &Path) -> std::io::Result<File> {
    open(path, OpenOptions::new().create(true).append(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_and_folders_are_private_even_if_they_existed() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a/b/file.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"old").unwrap();
        std::fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
        write(&path, b"new").unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        writeln!(append(&path).unwrap(), "more").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"newmore\n");
    }

    #[test]
    fn links_in_place_of_a_file_or_folder_are_refused() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("protected");
        std::fs::write(&target, b"keep").unwrap();
        let file = root.path().join("choice");
        std::os::unix::fs::symlink(&target, &file).unwrap();
        assert!(write(&file, b"chrome").is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"keep");
        let folder = root.path().join("folder");
        std::fs::create_dir(root.path().join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(root.path().join("elsewhere"), &folder).unwrap();
        assert!(write(&folder.join("x"), b"x").is_err());
        assert!(!root.path().join("elsewhere/x").exists());
    }
}
