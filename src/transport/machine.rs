//! What the kernel says of the machine's load, and the notes by which one
//! command of the toolkit tells another that it is loading the machine.
//!
//! Four files under `/proc` are read as text and parsed elsewhere, and one
//! more for a process whose number the caller has: `/proc/<pid>/stat`, which
//! holds the processor time the process has used. The rate of the kernel's
//! clock ticks, which those times are counted in, is read beside them. The
//! notes are small files in a directory of the user's runtime directory: A
//! `dsido load` command writes one while it runs and removes it when it
//! ends, and a long capture lists the ones whose process is still there, so
//! that it can state the load it was taken under. A command that holds an
//! idle inhibitor leaves one in the same way. The witness window leaves
//! one of whether it has the keyboard focus, which an injector told to wait
//! for a witness reads before it sends anything.

use std::path::{Path, PathBuf};

use super::{Fault, host};

/// The texts a machine's state is read from, each as it was read or with why
/// it was not.
#[derive(Debug, Clone)]
pub(crate) struct ProcTexts {
    pub loadavg: Result<String, Fault>,
    pub meminfo: Result<String, Fault>,
    pub cpuinfo: Result<String, Fault>,
    /// `/proc/stat`, whose first line is the time all processors spent in
    /// each state since boot, in clock ticks.
    pub stat: Result<String, Fault>,
    /// How many of the kernel's clock ticks make a second, as the kernel told
    /// this process when it started.
    pub clock_ticks_per_second: u64,
    /// The processors this process may run on, which a container or an
    /// affinity mask makes fewer than the machine has.
    pub available_parallelism: Option<u64>,
}

pub(crate) fn read_proc() -> ProcTexts {
    ProcTexts {
        loadavg: host::read_text(Path::new("/proc/loadavg")),
        meminfo: host::read_text(Path::new("/proc/meminfo")),
        cpuinfo: host::read_text(Path::new("/proc/cpuinfo")),
        stat: host::read_text(Path::new("/proc/stat")),
        clock_ticks_per_second: rustix::param::clock_ticks_per_second(),
        available_parallelism: std::thread::available_parallelism()
            .ok()
            .map(|count| count.get() as u64),
    }
}

/// `/proc/<pid>/stat` of a process, as text. The caller says which process:
/// Nothing here looks one up by a name.
pub(crate) fn read_process_stat(pid: i32) -> Result<String, Fault> {
    host::read_text(Path::new(&format!("/proc/{pid}/stat")))
}

/// The directory the notes are kept in, or why there is none.
fn notes_directory() -> Result<PathBuf, Fault> {
    host::env_var("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map(|dir| Path::new(&dir).join("lamco-dsi-tools"))
        .ok_or_else(|| {
            Fault::not_available(
                "XDG_RUNTIME_DIR is not set, so there is no place a load would be announced in",
            )
        })
}

/// Write the note of a load this process is about to put on the machine.
/// The path comes back for [`withdraw_load`].
pub(crate) fn announce_load(text: &str) -> Result<PathBuf, Fault> {
    let dir = notes_directory()?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| Fault::failed(format!("creating {}: {e}", dir.display())))?;
    let path = dir.join(format!("load-{}.json", std::process::id()));
    std::fs::write(&path, text)
        .map_err(|e| Fault::failed(format!("writing {}: {e}", path.display())))?;
    Ok(path)
}

/// Remove a note. One that is already gone is as good as removed.
pub(crate) fn withdraw_load(note: &Path) {
    let _ = std::fs::remove_file(note);
}

/// The text of every note whose process is still running. A note whose
/// process is gone was left by a load that was killed, and says nothing of
/// the machine now.
pub(crate) fn loads_announced() -> Result<Vec<String>, Fault> {
    notes_of_the_living("load-")
}

/// Write the note of an inhibitor this process holds: A lock that keeps the
/// session from being treated as idle. The path comes back for
/// [`withdraw_load`], which removes any note.
pub(crate) fn announce_inhibitor(text: &str) -> Result<PathBuf, Fault> {
    let dir = notes_directory()?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| Fault::failed(format!("creating {}: {e}", dir.display())))?;
    let path = dir.join(format!("inhibit-{}.json", std::process::id()));
    std::fs::write(&path, text)
        .map_err(|e| Fault::failed(format!("writing {}: {e}", path.display())))?;
    Ok(path)
}

/// The text of every note of an inhibitor whose process is still running.
pub(crate) fn inhibitors_announced() -> Result<Vec<String>, Fault> {
    notes_of_the_living("inhibit-")
}

/// The text of every note of a kind, by the start of its file's name, whose
/// process is still running.
fn notes_of_the_living(prefix: &str) -> Result<Vec<String>, Fault> {
    let dir = notes_directory()?;
    Ok(host::files_named(&dir, prefix, ".json")
        .into_iter()
        .filter(|path| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| stem.strip_prefix(prefix))
                .and_then(|pid| pid.parse::<i32>().ok())
                .is_some_and(|pid| host::process_name(pid).is_ok())
        })
        .filter_map(|path| host::read_text(&path).ok())
        .collect())
}

/// Write, or write anew, the note of this process's witness window. The
/// text goes to a file beside the note first and is moved over it, so that
/// a reader never finds half a note. The path comes back for
/// [`withdraw_load`], which removes any note.
#[cfg(feature = "input")]
pub(crate) fn announce_witness(text: &str) -> Result<PathBuf, Fault> {
    let dir = notes_directory()?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| Fault::failed(format!("creating {}: {e}", dir.display())))?;
    let path = dir.join(format!("witness-{}.json", std::process::id()));
    let beside = path.with_extension("writing");
    std::fs::write(&beside, text)
        .and_then(|()| std::fs::rename(&beside, &path))
        .map_err(|e| Fault::failed(format!("writing {}: {e}", path.display())))?;
    Ok(path)
}

/// The note of every witness window whose process is still running.
#[cfg(any(feature = "eis", feature = "input", feature = "kernel"))]
pub(crate) fn witnesses_announced() -> Result<Vec<String>, Fault> {
    notes_of_the_living("witness-")
}
