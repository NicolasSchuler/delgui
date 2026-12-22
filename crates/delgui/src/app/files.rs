//! File snapshots, overwrite checks and atomic replacement.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use super::{MAX_PANEL_BYTES, MAX_TARGET_BYTES};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct SavedFileStamp {
    pub(super) len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

pub(super) fn saved_file_stamp(path: &Path) -> Option<SavedFileStamp> {
    let metadata = path.metadata().ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        Some(SavedFileStamp {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            dev: metadata.dev(),
            ino: metadata.ino(),
        })
    }
    #[cfg(not(unix))]
    {
        Some(SavedFileStamp {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

/// Why a file did not become a panel's text, as the sentence to show.
///
/// Two cases because one of them is not a failure of the path: a file that is
/// there and is not text is still a file Git can report as changed, and
/// `Panel::bind_git_diff_input` keeps its place in the comparison.
#[derive(Debug)]
pub(super) enum ReadFailure {
    /// The bytes were read and are not UTF-8.
    NotText(String),
    /// Anything else: no such file, a folder, no permission, too large.
    Other(String),
}

impl From<ReadFailure> for String {
    fn from(failure: ReadFailure) -> Self {
        match failure {
            ReadFailure::NotText(message) | ReadFailure::Other(message) => message,
        }
    }
}

/// Read at most one byte beyond the supported panel size. Checking only after
/// `read_to_string` lets a multi-gigabyte file freeze or exhaust the GUI before
/// the friendly size error can ever be shown.
pub(super) fn read_panel_text(path: &Path) -> Result<String, ReadFailure> {
    let meta = std::fs::metadata(path).map_err(|e| panel_read_error(path, &e))?;
    if meta.file_type().is_dir() {
        return Err(ReadFailure::Other(format!(
            "{} is a folder. delgui compares one pair of files at a time.",
            path.display()
        )));
    }
    if !meta.file_type().is_file() {
        return Err(ReadFailure::Other(format!(
            "Could not read {} as text: it is not a regular file.",
            path.display()
        )));
    }
    if meta.len() > MAX_PANEL_BYTES as u64 {
        return Err(panel_too_large(path, meta.len() as usize));
    }
    let mut file = File::open(path).map_err(|e| panel_read_error(path, &e))?;
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take((MAX_PANEL_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| panel_read_error(path, &e))?;
    if bytes.len() > MAX_PANEL_BYTES {
        return Err(panel_too_large(path, bytes.len()));
    }
    String::from_utf8(bytes).map_err(|e| {
        ReadFailure::NotText(format!(
            "Could not read {} as text: {e}. delgui compares text.",
            path.display()
        ))
    })
}

/// The operating system's reason, and nothing about text: a path that does not
/// exist used to be reported as "could not read as text … delgui compares
/// text", which is beside the point when the cause is the path.
fn panel_read_error(path: &Path, error: &std::io::Error) -> ReadFailure {
    ReadFailure::Other(format!("Could not read {}: {error}.", path.display()))
}

fn panel_too_large(path: &Path, bytes: usize) -> ReadFailure {
    ReadFailure::Other(format!(
        "Could not read {}: it is {:.1} MB. delgui stops at {} MB so the GUI stays responsive.",
        path.display(),
        bytes as f64 / 1e6,
        MAX_PANEL_BYTES / 1_000_000
    ))
}

pub(super) fn paths_refer_to_same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if let (Ok(a), Ok(b)) = (a.canonicalize(), b.canonicalize())
        && a == b
    {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if let (Ok(a), Ok(b)) = (a.metadata(), b.metadata()) {
            return a.dev() == b.dev() && a.ino() == b.ino();
        }
    }
    false
}

/// The file that saving to `path` has to replace: the one its symbolic links lead
/// to, even if nothing is there yet. Replacing the link instead would leave that
/// file with its old text.
///
/// `merged` is the file Git waits for, and an exception. Saving to it replaces the
/// entry itself, link or not. So does an export to a link that leads there: a copy
/// must not reach Git's file.
///
/// # Errors
///
/// Fails if the links lead in a circle.
pub(super) fn save_destination(path: &Path, merged: Option<&Path>) -> io::Result<PathBuf> {
    // As many as Linux follows.
    const LINKS: usize = 40;
    let mut file = path.to_owned();
    for _ in 0..=LINKS {
        if merged.is_some_and(|merged| same_entry(&file, merged) || paths_refer_to_same_file(&file, merged)) {
            return Ok(path.to_owned());
        }
        let Ok(target) = file.read_link() else { return Ok(file) };
        // A relative one starts from the folder of its link.
        file = file.parent().unwrap_or(Path::new("")).join(target);
    }
    Err(io::Error::other("it is a link that leads back to itself"))
}

/// Whether `link` is a symbolic link whose target chain passes through or ends
/// at the directory entry `entry`.
///
/// Unlike `paths_refer_to_same_file`, this returns `false` for a hard link to a
/// regular `link`: atomically replacing a hard link leaves `link` pointing to
/// the original inode, whereas replacing a symlink's target changes what `link`
/// resolves to.
pub(super) fn symlink_chain_contains(link: &Path, entry: &Path) -> bool {
    const LINKS: usize = 40;
    let mut current = link.to_owned();
    for _ in 0..LINKS {
        let Ok(target) = current.read_link() else {
            return false;
        };
        current = current.parent().unwrap_or(Path::new("")).join(target);
        if same_entry(&current, entry) {
            return true;
        }
    }
    false
}

static SAVE_NONCE: AtomicU64 = AtomicU64::new(0);

/// Replace `path` only after all bytes have reached a sibling file. A failed
/// write therefore leaves the previous saved result intact.
pub(super) fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_then_replace(path, bytes, &SAVE_NONCE, |from, to| std::fs::rename(from, to))
}

fn write_then_replace(
    path: &Path,
    bytes: &[u8],
    nonce: &AtomicU64,
    replace: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    // Inspect the link itself rather than following it: `save_destination` has
    // already resolved symlinks except when deliberately replacing Git's own
    // `MERGED` entry (or an export link pointing to it).
    let existing = path.symlink_metadata().ok();
    if let Some(meta) = &existing
        && !meta.is_file()
        && !meta.file_type().is_symlink()
    {
        return Err(io::Error::other("choose a regular file as the destination"));
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut last_collision = None;
    for _ in 0..32 {
        let nonce = nonce.fetch_add(1, Ordering::Relaxed);
        // Short sibling name independent of `path`'s file name so valid
        // 236–255 byte target names never hit ENAMETOOLONG.
        let temp = parent.join(format!(".delgui-{}-{nonce}.tmp", std::process::id()));
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                last_collision = Some(e);
                continue;
            }
            Err(e) => return Err(e),
        };
        let result = (|| {
            if let Some(meta) = &existing && meta.is_file() {
                match file.set_permissions(meta.permissions()) {
                    Ok(()) => {}
                    Err(e) if matches!(e.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::Unsupported) => {}
                    Err(e) => return Err(e),
                }
            }
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            replace(&temp, path)?;
            // Best effort: not every platform lets a directory be opened, but
            // where it does this also makes the rename durable across power loss.
            if let Ok(dir) = File::open(parent) {
                let _ = dir.sync_all();
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        return result;
    }
    Err(last_collision.unwrap_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "could not reserve a save file",
        )
    }))
}

/// Rename replaces a directory entry, even when two names currently point to
/// the same inode. Resolve parent aliases without following the last symlink.
pub(super) fn same_entry(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    let entry = |path: &Path| {
        let parent = path.parent()?.as_os_str();
        let parent = if parent.is_empty() { Path::new(".") } else { Path::new(parent) };
        Some(parent.canonicalize().ok()?.join(path.file_name()?))
    };
    entry(a).zip(entry(b)).is_some_and(|(a, b)| a == b || two_spellings(&a, &b))
}

/// Whether two names in one folder are the same entry, on a disk that ignores case
/// or how an accent is written. Symlinks to a file and sibling hard links are
/// distinct directory entries even when they refer to the same target inode.
fn two_spellings(a: &Path, b: &Path) -> bool {
    let Some(parent) = a.parent().filter(|parent| Some(*parent) == b.parent()) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let (Ok(meta_a), Ok(meta_b)) = (a.symlink_metadata(), b.symlink_metadata()) else {
            return false;
        };
        if meta_a.dev() != meta_b.dev() || meta_a.ino() != meta_b.ino() {
            return false;
        }
        let target = (meta_a.dev(), meta_a.ino());
        let Ok(entries) = parent.read_dir() else {
            return false;
        };
        let same_inode: Vec<_> = entries
            .flatten()
            .filter(|entry| {
                entry
                    .path()
                    .symlink_metadata()
                    .is_ok_and(|meta| (meta.dev(), meta.ino()) == target)
            })
            .map(|entry| entry.file_name())
            .collect();
        if same_inode.len() == 1 {
            return true;
        }
        let resolve = |path: &Path| {
            let name = path.file_name()?;
            if let Some(exact) = same_inode.iter().find(|entry| entry.as_os_str() == name) {
                return Some(exact);
            }
            let lower = name.to_string_lossy().to_lowercase();
            let mut matched = same_inode
                .iter()
                .filter(|entry| entry.to_string_lossy().to_lowercase() == lower);
            let first = matched.next()?;
            matched.next().is_none().then_some(first)
        };
        resolve(a).zip(resolve(b)).is_some_and(|(ea, eb)| ea == eb)
    }
    #[cfg(not(unix))]
    {
        let listed = |path: &Path| {
            parent
                .read_dir()
                .ok()
                .is_some_and(|mut entries| entries.any(|entry| entry.is_ok_and(|entry| entry.path() == path)))
        };
        paths_refer_to_same_file(a, b) && !(listed(a) && listed(b))
    }
}

/// Git's conflict target can contain all three inputs, markers and context.
/// Reject devices and bound the read even if the file grows after metadata.
pub(super) fn target_bytes(path: &Path) -> io::Result<Vec<u8>> {
    const LIMIT: u64 = MAX_TARGET_BYTES as u64;
    let metadata = path.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::other("expected a regular file"));
    }
    let too_large = || io::Error::other("the file is too large to verify safely");
    if metadata.len() > LIMIT {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(too_large());
    }
    Ok(bytes)
}

pub(super) fn matches_snapshot(path: &Path, expected: &[u8]) -> io::Result<bool> {
    let metadata = path.metadata()?;
    if !metadata.is_file() || metadata.len() != expected.len() as u64 {
        return Ok(false);
    }
    Ok(target_bytes(path)? == expected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Whoever reads from the pipe would wait for ever, and find a file there.
    #[test]
    fn a_save_replaces_neither_a_folder_nor_a_pipe() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, pipe) = (dir.path().join("folder"), dir.path().join("pipe"));
        fs::create_dir(&folder).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        for path in [folder, pipe] {
            let kind = path.metadata().unwrap().file_type();
            let refusal = atomic_write(&path, b"text").unwrap_err().to_string();
            assert_eq!(refusal, "choose a regular file as the destination");
            assert_eq!(path.metadata().unwrap().file_type(), kind);
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2, "something is left beside them");
    }

    #[test]
    fn a_failed_replace_cleans_up_only_its_own_sibling() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("result");
        let collision = dir.path().join(format!(".delgui-{}-0.tmp", std::process::id()));
        fs::write(&target, b"saved").unwrap();
        fs::write(&collision, b"someone else's file").unwrap();
        let nonce = AtomicU64::new(0);
        let error = write_then_replace(&target, b"new", &nonce, |temp, path| {
            assert_ne!(temp, collision);
            assert_eq!(fs::read(temp).unwrap(), b"new");
            assert_eq!(fs::read(path).unwrap(), b"saved");
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        }).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(nonce.load(Ordering::Relaxed), 2);
        assert_eq!(fs::read(&target).unwrap(), b"saved");
        assert_eq!(fs::read(&collision).unwrap(), b"someone else's file");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn exhausting_save_names_leaves_all_files_intact() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("result");
        fs::write(&target, b"saved").unwrap();
        let sibling = |i| dir.path().join(format!(".delgui-{}-{i}.tmp", std::process::id()));
        for i in 0..32 {
            fs::write(sibling(i), [i]).unwrap();
        }
        let error = write_then_replace(&target, b"new", &AtomicU64::new(0), |_, _| {
            panic!("no save name was available")
        }).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(target).unwrap(), b"saved");
        for i in 0..32 {
            assert_eq!(fs::read(sibling(i)).unwrap(), [i]);
        }
    }

    #[test]
    fn long_file_names_and_hard_link_case_variants_behave_safely() {
        let dir = tempfile::tempdir().unwrap();
        let long = dir.path().join("a".repeat(250));
        atomic_write(&long, b"long name").unwrap();
        assert_eq!(fs::read(&long).unwrap(), b"long name");

        let file = dir.path().join("file.txt");
        let other = dir.path().join("other.txt");
        fs::write(&file, b"hi").unwrap();
        fs::hard_link(&file, &other).unwrap();
        assert!(!same_entry(&dir.path().join("FILE.TXT"), &other));
        assert!(!same_entry(&file, &other));
        #[cfg(unix)]
        {
            let link = dir.path().join("link.txt");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            assert!(!same_entry(&dir.path().join("FILE.TXT"), &link));
        }
    }
}
