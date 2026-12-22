//! Finding a program the way a terminal does, and a little further.
//!
//! A shell's `PATH` names every folder with tools in it. Finder, the Dock and
//! some Linux launchers hand an app the system's short one instead, so a program
//! that `PATH` does not have at all is looked for where package managers put it.

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

/// Where `delta` and `git` are looked for if `PATH` does not have them, in
/// order. `~` stands for the home folder.
///
/// Public so a frontend can name them.
pub const INSTALL_FOLDERS: [&str; 6] = [
    "/opt/homebrew/bin",              // Homebrew on Apple silicon
    "/usr/local/bin",                 // Homebrew on Intel
    "/home/linuxbrew/.linuxbrew/bin", // Homebrew on Linux
    "/opt/local/bin",                 // MacPorts
    "~/.cargo/bin",
    "~/.local/bin",
];

/// The folders to look in, in order.
pub(crate) struct Folders {
    /// The ones `PATH` names. A program in one of them always wins, because it
    /// is what the same command starts in a terminal.
    pub(crate) path: Vec<PathBuf>,
    /// [`INSTALL_FOLDERS`].
    pub(crate) install: Vec<PathBuf>,
}

impl Folders {
    pub(crate) fn of_this_process() -> Self {
        let home = std::env::home_dir();
        Self {
            path: std::env::var_os("PATH")
                .iter()
                .flat_map(std::env::split_paths)
                // Ignore empty PATH entries so `PATH=""` or `PATH=":/usr/bin"` never
                // runs an arbitrary binary from the current working directory.
                .filter(|folder| !folder.as_os_str().is_empty())
                .collect(),
            install: INSTALL_FOLDERS.iter().filter_map(|folder| match folder.strip_prefix("~/") {
                Some(folder) => home.as_ref().map(|home| home.join(folder)),
                None => Some(folder.into()),
            }).collect(),
        }
    }

    /// The program to start for `name`: a full path if one of the folders has
    /// it, and otherwise the bare name, so that starting it reports it missing.
    pub(crate) fn find(&self, name: &str) -> PathBuf {
        first(&self.path, name).or_else(|| self.installed(name)).unwrap_or_else(|| name.into())
    }

    /// The copy a package manager installed, whatever `PATH` has.
    pub(crate) fn installed(&self, name: &str) -> Option<PathBuf> {
        first(&self.install, name)
    }

    /// Another copy of `name` after `skip` on `PATH`, then in [`INSTALL_FOLDERS`].
    pub(crate) fn find_other(&self, name: &str, skip: &Path) -> Option<PathBuf> {
        self.path
            .iter()
            .chain(&self.install)
            .find_map(|folder| {
                let candidate = folder.join(name);
                if !can_be_started(&candidate) {
                    return None;
                }
                let absolute = std::path::absolute(candidate).ok()?;
                (absolute != skip).then_some(absolute)
            })
    }
}

/// `PATH` can hold relative folders, and a child may start in another folder
/// than this process did, so the answer is always a full path.
fn first(folders: &[PathBuf], name: &str) -> Option<PathBuf> {
    folders.iter().find_map(|folder| {
        let program = folder.join(name);
        can_be_started(&program).then(|| std::path::absolute(program).ok()).flatten()
    })
}

/// A shell passes over a folder of that name and a file this process may not execute.
fn can_be_started(program: &Path) -> bool {
    if !program.metadata().is_ok_and(|file| file.is_file()) {
        return false;
    }
    let Ok(c_path) = CString::new(program.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c_path` is a valid NUL-terminated path and `access` reads it
    // without retaining the pointer.
    unsafe { libc::access(c_path.as_ptr(), libc::X_OK) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;

    fn test_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("delgui-programs-{label}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// `parent/folder`, holding a program for each name.
    fn folder_with(parent: &Path, folder: &str, programs: &[&str]) -> PathBuf {
        let folder = parent.join(folder);
        fs::create_dir_all(&folder).unwrap();
        for program in programs {
            fs::write(folder.join(program), "").unwrap();
            fs::set_permissions(folder.join(program), fs::Permissions::from_mode(0o755)).unwrap();
        }
        folder
    }

    #[test]
    fn install_folders_are_searched_only_for_what_path_lacks() {
        let dir = test_dir("order");
        let shell = folder_with(&dir, "shell", &["delta"]);
        let brew = folder_with(&dir, "brew", &["delta"]);
        let home = folder_with(&dir, "home", &["delta", "git"]);
        let missing = dir.join("no-such-folder");
        let find = |path: &[&PathBuf], name: &str| Folders {
            path: path.iter().copied().cloned().collect(),
            install: vec![missing.clone(), brew.clone(), home.clone()],
        }.find(name);

        assert_eq!(find(&[&missing, &shell], "delta"), shell.join("delta"), "PATH has it");
        assert_eq!(find(&[&home, &shell], "delta"), home.join("delta"), "in PATH's own order");
        assert_eq!(find(&[&missing], "delta"), brew.join("delta"), "the first install folder with it");
        assert_eq!(find(&[&shell], "git"), home.join("git"), "each program for itself");
        assert_eq!(find(&[], "delta"), brew.join("delta"), "no PATH at all");
        assert_eq!(find(&[&shell], "less"), Path::new("less"), "nowhere, so its own name");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_or_a_file_that_cannot_run_is_passed_over() {
        let dir = test_dir("permission");
        let good = folder_with(&dir, "good", &["delta"]);
        let text = folder_with(&dir, "text", &["delta"]);
        fs::set_permissions(text.join("delta"), fs::Permissions::from_mode(0o644)).unwrap();
        let folder = folder_with(&dir, "folder", &[]);
        fs::create_dir(folder.join("delta")).unwrap();
        let link = folder_with(&dir, "link", &[]);
        std::os::unix::fs::symlink(dir.join("gone"), link.join("delta")).unwrap();

        let folders = Folders { path: vec![text, folder, link], install: vec![good.clone()] };
        assert_eq!(folders.find("delta"), good.join("delta"));

        // Mode 0o641 has an execute bit for "other", not for the owner (us).
        let other_only = folder_with(&dir, "other_only", &["delta"]);
        fs::set_permissions(other_only.join("delta"), fs::Permissions::from_mode(0o641)).unwrap();
        let folders = Folders { path: vec![other_only], install: vec![good.clone()] };
        assert_eq!(folders.find("delta"), good.join("delta"));
        fs::remove_dir_all(dir).unwrap();
    }
}
