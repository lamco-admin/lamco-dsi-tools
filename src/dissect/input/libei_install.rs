//! What of libei is installed on this machine.
//!
//! Two different things answer to "the libei version", and they are recorded
//! apart:
//!
//! - The development package, asked through `pkg-config`. It says which
//!   version is installed for building against. A machine that only runs a
//!   compositor usually has no development package, and a version here says
//!   nothing certain about the library a compositor has loaded.
//! - The runtime library, found by its file name in the library directories:
//!   `libei.so.1` gives the soname version, `libei.so.1.4.1` the full one. No
//!   development package is needed for that.
//!
//! `libei` is the client side and `libeis` the side a compositor uses to serve
//! it; both are looked for. The toolkit's own libei connection uses neither:
//! it speaks the protocol itself.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::Serialize;

use crate::capture::{CaptureSink, Gates};
use crate::dissect::session::compositor;
use crate::dissector::{Descriptor, Dissector, FellShort, Observation};
use crate::lens::eis_assumption::{self, AssumedEisSupport};
use crate::record::{Kind, Native, Record};
use crate::transport::host;
use crate::transport::program::{self, ProgramFault, ProgramOutput};

const MECHANISM: (&str, &str) = ("libei-install", "input.libei_install");

const DEVELOPMENT_MEMBER: &str = "development_package";
const RUNTIME_MEMBER: &str = "runtime_library";

/// The two libraries, each with its `pkg-config` module name.
const LIBRARIES: [(&str, &str); 2] = [("libei", "libei-1.0"), ("libeis", "libeis-1.0")];

const CAVEAT: &str = "development package version: what is installed for building against, \
                      which is not necessarily the library a compositor has loaded";

/// Directories searched as they are.
const LIBRARY_DIRECTORIES: [&str; 7] = [
    "/usr/lib",
    "/usr/lib64",
    "/lib",
    "/lib64",
    "/usr/local/lib",
    "/usr/local/lib64",
    "/run/current-system/sw/lib",
];

/// Directories whose multiarch subdirectories (`x86_64-linux-gnu` and the
/// like) are searched too.
const MULTIARCH_PARENTS: [&str; 2] = ["/usr/lib", "/lib"];

// ── Pure: what was read, as records ─────────────────────────────────────────

fn development_record(
    library: &str,
    module: &str,
    answer: Result<&ProgramOutput, &ProgramFault>,
) -> Record {
    let version = match answer {
        Ok(output) => Native::Str(output.stdout.trim().to_owned()),
        Err(fault) => Native::not_read(fault.to_string()),
    };
    Record::observed_now(
        MECHANISM,
        DEVELOPMENT_MEMBER,
        Kind::Snapshot,
        Native::Map(vec![
            ("library".to_owned(), Native::Str(library.to_owned())),
            (
                "command".to_owned(),
                Native::Str(format!("pkg-config --modversion {module}")),
            ),
            ("version".to_owned(), version),
            ("caveat".to_owned(), Native::Str(CAVEAT.to_owned())),
        ]),
    )
}

/// The versions a shared library's file name states: the soname version (the
/// first number after `.so.`) and the full version when the name has more
/// than one number. A bare `libei.so` is the development symlink and states
/// neither, so it is not a runtime library.
fn versions_in_file_name(file_name: &str, library: &str) -> Option<(String, Option<String>)> {
    let version = file_name.strip_prefix(library)?.strip_prefix(".so.")?;
    let all_numeric = !version.is_empty()
        && version
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
    if !all_numeric {
        return None;
    }
    let soname = version.split('.').next()?.to_owned();
    let full = version.contains('.').then(|| version.to_owned());
    Some((soname, full))
}

/// One runtime library file that was found.
fn runtime_record(library: &str, path: &Path) -> Option<Record> {
    let file_name = path.file_name()?.to_str()?;
    let (soname_version, library_version) = versions_in_file_name(file_name, library)?;
    Some(Record::observed_now(
        MECHANISM,
        RUNTIME_MEMBER,
        Kind::Snapshot,
        Native::Map(vec![
            ("library".to_owned(), Native::Str(library.to_owned())),
            ("found".to_owned(), Native::Bool(true)),
            (
                "path".to_owned(),
                Native::Str(path.to_string_lossy().into_owned()),
            ),
            ("soname_version".to_owned(), Native::Str(soname_version)),
            (
                "library_version".to_owned(),
                library_version.map_or_else(
                    || Native::not_read("the file name states only the soname version"),
                    Native::Str,
                ),
            ),
            (
                "source".to_owned(),
                Native::Str("file name in a library directory".to_owned()),
            ),
        ]),
    ))
}

/// The record for a library that was looked for and not found, with where it
/// was looked for. "Not found in these directories" is all it says: a library
/// installed somewhere else would not be seen.
fn not_found_record(library: &str, searched: &[PathBuf]) -> Record {
    Record::observed_now(
        MECHANISM,
        RUNTIME_MEMBER,
        Kind::Snapshot,
        Native::Map(vec![
            ("library".to_owned(), Native::Str(library.to_owned())),
            ("found".to_owned(), Native::Bool(false)),
            (
                "searched".to_owned(),
                Native::List(
                    searched
                        .iter()
                        .map(|dir| Native::Str(dir.to_string_lossy().into_owned()))
                        .collect(),
                ),
            ),
        ]),
    )
}

/// The runtime records for one library, given the files whose names start
/// with its name.
fn runtime_records(library: &str, candidates: &[PathBuf], searched: &[PathBuf]) -> Vec<Record> {
    let found: Vec<Record> = candidates
        .iter()
        .filter_map(|path| runtime_record(library, path))
        .collect();
    if found.is_empty() {
        vec![not_found_record(library, searched)]
    } else {
        found
    }
}

// ── Reading the system ──────────────────────────────────────────────────────

/// The library directories that exist, each once. On a system where `/lib`
/// is a link to `/usr/lib` the two are one directory and are searched once.
fn search_directories() -> Vec<PathBuf> {
    let named = LIBRARY_DIRECTORIES.iter().map(PathBuf::from);
    let multiarch = MULTIARCH_PARENTS.iter().flat_map(|parent| {
        host::subdirectories(Path::new(parent))
            .into_iter()
            .filter(|dir| {
                dir.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.contains("-linux-"))
            })
    });

    let mut directories: Vec<PathBuf> = Vec::new();
    for dir in named
        .chain(multiarch)
        .filter_map(|dir| host::real_directory(&dir))
    {
        if !directories.contains(&dir) {
            directories.push(dir);
        }
    }
    directories
}

async fn observe_install() -> Vec<Record> {
    let searched = search_directories();
    let mut records = Vec::new();
    for (library, module) in LIBRARIES {
        let answer = program::run("pkg-config", &["--modversion", module]).await;
        records.push(development_record(library, module, answer.as_ref()));

        let candidates: Vec<PathBuf> = searched
            .iter()
            .flat_map(|dir| host::files_named(dir, &format!("{library}.so."), ""))
            .collect();
        records.extend(runtime_records(library, &candidates, &searched));
    }
    records
}

struct LibeiInstallDissector {
    descriptor: Descriptor,
}

#[async_trait::async_trait(?Send)]
impl Dissector for LibeiInstallDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    /// Each fact that cannot be read is a record saying so, so there is no
    /// failure of the whole.
    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        Ok(observe_install().await)
    }
}

pub(crate) fn dissector() -> Box<dyn Dissector> {
    Box::new(LibeiInstallDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM.0,
            function: "input",
            transport: "host",
            observability: "polled",
            finding_prefix: MECHANISM.1,
            gates: Gates::NONE,
        },
    })
}

/// The install records as text.
pub(crate) fn print_records(records: &[Record]) {
    let text =
        |record: &Record, key: &str| record.field(key).map_or_else(String::new, Native::to_text);

    println!("Development package (pkg-config; says what is installed for building):");
    for record in records.iter().filter(|r| r.member == DEVELOPMENT_MEMBER) {
        // pkg-config explains a miss over several lines; the first says it,
        // and the record keeps them all.
        let version = text(record, "version");
        let cut = if version.lines().count() > 1 {
            " ...)"
        } else {
            ""
        };
        println!(
            "  {:<7} {}{cut}",
            text(record, "library"),
            version.lines().next().unwrap_or_default()
        );
    }
    println!("Runtime library (file names in the library directories):");
    for record in records.iter().filter(|r| r.member == RUNTIME_MEMBER) {
        if matches!(record.field("found"), Some(Native::Bool(true))) {
            println!(
                "  {:<7} {}  soname version {}, library version {}",
                text(record, "library"),
                text(record, "path"),
                text(record, "soname_version"),
                text(record, "library_version")
            );
        } else {
            println!(
                "  {:<7} not found in the {} directories searched",
                text(record, "library"),
                record
                    .field("searched")
                    .and_then(Native::as_list)
                    .map_or(0, <[Native]>::len)
            );
        }
    }
}

#[derive(clap::Parser)]
pub(crate) struct EisDiagnoseArgs {
    /// Output format
    #[arg(short, long, default_value = "text")]
    pub format: String,
}

/// What `eis diagnose` adds to the records: the table's assumption, labeled.
#[derive(Debug, Serialize)]
struct DiagnoseSummary {
    assumed_eis_support: AssumedEisSupport,
}

/// The name the table is asked about when no compositor was identified.
const NOT_IDENTIFIED: &str = "(compositor not identified)";

/// `eis diagnose`: what of libei is installed, which compositor is running,
/// and what the built-in table assumes about it. Nothing is connected to.
pub(crate) async fn run_diagnose(
    tool: &'static str,
    args: &EisDiagnoseArgs,
    sink: &CaptureSink,
) -> Result<()> {
    let mut observation = Observation::begin(tool);
    observation.run(dissector().as_mut()).await?;
    observation.run(compositor::dissector().as_mut()).await?;
    let capture = observation.close();

    let summary = DiagnoseSummary {
        assumed_eis_support: eis_assumption::assumed_for(
            compositor::compositor_named(&capture.records).unwrap_or(NOT_IDENTIFIED),
        ),
    };
    let sink = CaptureSink {
        json: sink.json || args.format == "json",
        out: sink.out.clone(),
        shareable: sink.shareable,
    };
    if sink.emit(&capture.with_summary(&summary))? {
        return Ok(());
    }

    println!("=== libei on this machine ===");
    print_records(&capture.records);
    println!();
    compositor::print_records(&capture.records);
    println!();
    eis_assumption::print(&summary.assumed_eis_support);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_name_states_the_soname_version_and_sometimes_the_full_one() {
        assert_eq!(
            versions_in_file_name("libei.so.1", "libei"),
            Some(("1".to_owned(), None))
        );
        assert_eq!(
            versions_in_file_name("libei.so.1.4.1", "libei"),
            Some(("1".to_owned(), Some("1.4.1".to_owned())))
        );
        assert_eq!(
            versions_in_file_name("libeis.so.1.5.0", "libeis"),
            Some(("1".to_owned(), Some("1.5.0".to_owned())))
        );
    }

    #[test]
    fn names_that_are_not_a_versioned_library_are_passed_over() {
        // The development symlink, the other library, and a debug file.
        assert_eq!(versions_in_file_name("libei.so", "libei"), None);
        assert_eq!(versions_in_file_name("libeis.so.1", "libei"), None);
        assert_eq!(versions_in_file_name("libei.so.1.debug", "libei"), None);
        assert_eq!(versions_in_file_name("libei.so.", "libei"), None);
    }

    #[test]
    fn the_development_version_is_recorded_with_its_caveat() {
        let answer = ProgramOutput {
            stdout: "1.4.1\n".to_owned(),
            stderr: String::new(),
        };
        let record = development_record("libei", "libei-1.0", Ok(&answer));
        assert_eq!(record.member, "development_package");
        assert_eq!(
            record.field("version").and_then(Native::as_str),
            Some("1.4.1")
        );
        assert_eq!(
            record.field("command").and_then(Native::as_str),
            Some("pkg-config --modversion libei-1.0")
        );
        assert!(
            record
                .field("caveat")
                .and_then(Native::as_str)
                .is_some_and(|c| c.starts_with("development package version"))
        );
    }

    #[test]
    fn no_pkg_config_answer_is_not_read_and_is_not_called_absent() {
        // pkg-config exits 1 when it has no such module, which says only that
        // the development package is not installed.
        let fault = ProgramFault::ExitedNonZero {
            program: "pkg-config".to_owned(),
            code: Some(1),
            stderr: "Package libei-1.0 was not found".to_owned(),
        };
        let record = development_record("libei", "libei-1.0", Err(&fault));
        let reason = record
            .field("version")
            .and_then(Native::why_not_read)
            .unwrap();
        assert!(reason.contains("exited with status 1"));

        let missing = ProgramFault::Absent {
            program: "pkg-config".to_owned(),
        };
        let record = development_record("libei", "libei-1.0", Err(&missing));
        assert!(
            record
                .field("version")
                .and_then(Native::why_not_read)
                .is_some_and(|reason| reason.contains("not installed"))
        );
    }

    #[test]
    fn a_runtime_library_is_recorded_without_the_development_package() {
        let candidates = [
            PathBuf::from("/usr/lib/x86_64-linux-gnu/libei.so.1"),
            PathBuf::from("/usr/lib/x86_64-linux-gnu/libei.so.1.4.1"),
        ];
        let records = runtime_records("libei", &candidates, &[PathBuf::from("/usr/lib")]);
        assert_eq!(records.len(), 2);
        assert_eq!(
            records[0].field("soname_version").and_then(Native::as_str),
            Some("1")
        );
        assert!(
            records[0]
                .field("library_version")
                .and_then(Native::why_not_read)
                .is_some()
        );
        assert_eq!(
            records[1].field("library_version").and_then(Native::as_str),
            Some("1.4.1")
        );
    }

    #[test]
    fn a_library_that_was_not_found_says_where_it_was_looked_for() {
        let searched = [PathBuf::from("/usr/lib"), PathBuf::from("/usr/lib64")];
        let records = runtime_records("libeis", &[], &searched);
        assert_eq!(records.len(), 1);
        assert!(matches!(
            records[0].field("found"),
            Some(Native::Bool(false))
        ));
        assert_eq!(
            records[0]
                .field("searched")
                .and_then(Native::as_list)
                .map(<[Native]>::len),
            Some(2)
        );
    }
}
