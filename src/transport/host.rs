//! Plain facts of the host: environment variables, files, and `/proc`.
//!
//! These are the reads that need no protocol. They sit here with the other
//! transports so that a dissector's own code is only about turning what was
//! read into records, and can be tested with what was read handed to it.

use std::path::{Path, PathBuf};

use super::Fault;

/// An environment variable's value. Nothing when it is unset, and nothing when
/// it holds bytes that are not text, since no record could show those.
pub(crate) fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// A text file, whole.
/// Whether something is at a path. Nothing is opened and nothing is read.
#[cfg(feature = "capture")]
pub(crate) fn is_there(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

pub(crate) fn read_text(path: &Path) -> Result<String, Fault> {
    std::fs::read_to_string(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            Fault::not_available(format!("{} does not exist", path.display()))
        }
        std::io::ErrorKind::PermissionDenied => {
            Fault::refused(format!("{} may not be read: {e}", path.display()))
        }
        _ => Fault::failed(format!("reading {}: {e}", path.display())),
    })
}

/// The files directly inside `dir` whose names start with `prefix` and end
/// with `suffix`, sorted. A directory that does not exist has none.
pub(crate) fn files_named(dir: &Path, prefix: &str, suffix: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(prefix) && name.ends_with(suffix))
        })
        .collect();
    found.sort();
    found
}

/// The directories directly inside `dir`, sorted.
pub(crate) fn subdirectories(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    found.sort();
    found
}

/// A directory's real path, with symbolic links followed. Nothing when it
/// does not exist. Two names for one directory give the same answer, which is
/// how a caller avoids reading it twice.
pub(crate) fn real_directory(dir: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(dir).ok().filter(|path| path.is_dir())
}

/// The short name the kernel holds for a process (`/proc/<pid>/comm`).
pub(crate) fn process_name(pid: i32) -> Result<String, Fault> {
    read_text(Path::new(&format!("/proc/{pid}/comm"))).map(|name| name.trim_end().to_owned())
}

/// The program a process is running (`/proc/<pid>/exe`).
pub(crate) fn process_executable(pid: i32) -> Result<PathBuf, Fault> {
    let link = format!("/proc/{pid}/exe");
    std::fs::read_link(&link).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Fault::not_available(format!("{link} does not exist")),
        std::io::ErrorKind::PermissionDenied => {
            Fault::refused(format!("{link} may not be read: {e}"))
        }
        _ => Fault::failed(format!("reading {link}: {e}")),
    })
}

/// The user and group identifiers a process runs with, as the kernel lists
/// them in `/proc/<pid>/status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProcessIds {
    pub real_uid: u32,
    pub effective_uid: u32,
    pub real_gid: u32,
    pub effective_gid: u32,
    /// The supplementary groups.
    pub groups: Vec<u32>,
}

/// The identifiers in the text of a `status` file: The `Uid:` and `Gid:`
/// lines give real, effective, saved and filesystem identifiers in that
/// order, and `Groups:` the supplementary groups.
pub(crate) fn ids_in_status(status: &str) -> Option<ProcessIds> {
    let numbers = |label: &str| -> Option<Vec<u32>> {
        let line = status.lines().find_map(|line| line.strip_prefix(label))?;
        line.split_whitespace().map(|n| n.parse().ok()).collect()
    };
    let (uids, gids) = (numbers("Uid:")?, numbers("Gid:")?);
    Some(ProcessIds {
        real_uid: *uids.first()?,
        effective_uid: *uids.get(1)?,
        real_gid: *gids.first()?,
        effective_gid: *gids.get(1)?,
        groups: numbers("Groups:").unwrap_or_default(),
    })
}

/// The identifiers this process runs with.
pub(crate) fn own_ids() -> Result<ProcessIds, Fault> {
    let path = Path::new("/proc/self/status");
    let status = read_text(path)?;
    ids_in_status(&status).ok_or_else(|| {
        Fault::failed(format!(
            "{} has no Uid and Gid lines to read",
            path.display()
        ))
    })
}

/// Who owns a file and what its permission bits are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ownership {
    /// The permission bits, without the file type.
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
}

/// The ownership of a file, or nothing when it does not exist. The file is
/// not opened.
pub(crate) fn ownership(path: &Path) -> Result<Option<Ownership>, Fault> {
    use std::os::unix::fs::MetadataExt;
    match std::fs::metadata(path) {
        Ok(found) => Ok(Some(Ownership {
            mode: found.mode() & 0o7777,
            uid: found.uid(),
            gid: found.gid(),
        })),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Fault::failed(format!("reading {}: {e}", path.display()))),
    }
}

#[cfg(test)]
mod tests {
    use super::super::FaultKind;
    use super::*;

    #[test]
    fn a_missing_file_is_not_available() {
        let fault = read_text(Path::new("/nonexistent/dsi-tools/file")).unwrap_err();
        assert_eq!(fault.kind, FaultKind::NotAvailable);
    }

    #[test]
    fn this_process_has_a_name_and_a_program() {
        let pid = i32::try_from(std::process::id()).unwrap();
        assert_ne!(process_name(pid).unwrap(), "");
        assert!(process_executable(pid).unwrap().is_absolute());
    }

    #[test]
    fn files_are_matched_by_prefix_and_suffix() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/portals");
        let found = files_named(&fixtures, "", ".portal");
        let names: Vec<&str> = found
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()))
            .collect();
        assert_eq!(names, ["example-gnome.portal", "example-wlr.portal"]);
        assert_eq!(
            files_named(Path::new("/nonexistent/dsi-tools"), "", ""),
            Vec::<std::path::PathBuf>::new()
        );
    }

    #[test]
    fn the_identifiers_are_the_first_two_numbers_of_each_line() {
        let status = "Name:\tdsido\nUid:\t1000\t0\t0\t0\nGid:\t1000\t1000\t1000\t1000\n\
                      Groups:\t4 24 995 1000 \n";
        assert_eq!(
            ids_in_status(status),
            Some(ProcessIds {
                real_uid: 1000,
                effective_uid: 0,
                real_gid: 1000,
                effective_gid: 1000,
                groups: vec![4, 24, 995, 1000],
            })
        );
        // No supplementary group is a line with nothing after its label.
        let alone = "Uid:\t0\t0\t0\t0\nGid:\t0\t0\t0\t0\nGroups:\t\n";
        assert_eq!(ids_in_status(alone).unwrap().groups, Vec::<u32>::new());
        assert_eq!(ids_in_status("Name:\tx\n"), None);
        assert_eq!(ids_in_status("Uid:\tabc\t0\nGid:\t0\t0\n"), None);
    }

    #[test]
    fn this_process_has_identifiers_and_a_missing_file_has_no_owner() {
        let ids = own_ids().unwrap();
        // The tests are not run set-user-ID.
        assert_eq!(ids.real_uid, ids.effective_uid);
        assert_eq!(
            ownership(Path::new("/nonexistent/dsi-tools/node")).unwrap(),
            None
        );
        // A container may mount the root directory read-only, so only that
        // its owner may read and search it is held.
        let root = ownership(Path::new("/")).unwrap().unwrap();
        assert_eq!(root.uid, 0);
        assert_eq!(root.mode & 0o500, 0o500);
    }
}
