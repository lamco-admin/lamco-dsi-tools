//! A portal session's restore token, and the file it is kept in.
//!
//! A `ScreenCast` or `RemoteDesktop` session that asks for persistence is
//! answered, by `Start`, with a restore token. Sent with the next session, it
//! lets the portal start that one without asking a person again. The token is
//! used up by being sent: A session that was restored is answered with a new
//! one, which is the token for the session after it.
//!
//! A token is a credential. It stands for a person's consent to share a
//! screen or to hand over the keyboard and the pointer. It is therefore kept
//! in one place only, the file the user names, which is written with mode
//! 0600. No capture holds a token's text: What a capture says of one is its
//! length and its SHA-256, which is enough to tell whether two runs held the
//! same token and says nothing a portal would take.

use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::Fault;
use crate::fingerprint;

/// The mode the token's file is given: Its owner may read and write it, and
/// nobody else may do either.
const FILE_MODE: u32 = 0o600;

/// The portal's `persist_mode` values.
pub(crate) const DO_NOT_PERSIST: u32 = 0;
pub(crate) const WHILE_RUNNING: u32 = 1;
pub(crate) const UNTIL_REVOKED: u32 = 2;

/// A `persist_mode` in the portal's numbers as the portal library's type. A
/// number the portal does not define asks for nothing.
pub(crate) fn portal_mode(mode: u32) -> ashpd::desktop::PersistMode {
    use ashpd::desktop::PersistMode;
    match mode {
        WHILE_RUNNING => PersistMode::Application,
        UNTIL_REVOKED => PersistMode::ExplicitlyRevoked,
        _ => PersistMode::DoNot,
    }
}

/// What a session asks of the portal about persistence, and where a token it
/// is answered with goes.
#[derive(Clone, Default)]
pub(crate) struct Persistence {
    /// The `persist_mode` option, in the portal's own numbers.
    pub mode: u32,
    /// The token to send, read from the file.
    pub token: Option<String>,
    /// The file a token the portal issues is written to.
    pub file: Option<PathBuf>,
}

// The derived form would print the token wherever a caller's state is
// logged.
impl std::fmt::Debug for Persistence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Persistence")
            .field("mode", &self.mode)
            .field("token", &self.token.as_deref().map(Fingerprint::of))
            .field("file", &self.file)
            .finish()
    }
}

impl Persistence {
    /// What a first-time caller asks: Nothing kept, and no token sent.
    pub(crate) fn none() -> Self {
        Self::default()
    }

    /// The token that is sent, as what a capture may hold of it.
    pub(crate) fn sent(&self) -> Option<Fingerprint> {
        self.token.as_deref().map(Fingerprint::of)
    }

    /// Whether anything of this is out of the ordinary: A mode other than
    /// the default, or a token to send.
    pub(crate) fn asks_anything(&self) -> bool {
        self.mode != DO_NOT_PERSIST || self.token.is_some()
    }
}

/// What a capture holds of a token: How long it is and its SHA-256.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fingerprint {
    /// In bytes.
    pub length: u64,
    pub sha256: String,
}

impl Fingerprint {
    pub(crate) fn of(token: &str) -> Self {
        Self {
            length: token.len() as u64,
            sha256: fingerprint::sha256_hex(token.as_bytes()),
        }
    }
}

/// The token a file holds: Its text with the white space around it taken
/// off. A file that is not there, or holds nothing, holds no token, which is
/// how a first run finds the file it will write to.
pub(crate) fn read(path: &Path) -> Result<Option<String>, Fault> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let token = text.trim();
            Ok((!token.is_empty()).then(|| token.to_owned()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Fault::failed(format!(
            "reading the restore token from {}: {e}",
            path.display()
        ))),
    }
}

/// Write a token to its file, which only its owner can then read. A file
/// that was there is given that mode before the token goes into it, so the
/// token is at no time in a file others can read.
pub(crate) fn store(path: &Path, token: &str) -> Result<(), Fault> {
    let failed = |doing: &str, e: std::io::Error| {
        Fault::failed(format!(
            "{doing} the restore token file {}: {e}",
            path.display()
        ))
    };
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(FILE_MODE)
        .open(path)
        .map_err(|e| failed("opening", e))?;
    // `mode` applies only to a file that is created here.
    file.set_permissions(std::fs::Permissions::from_mode(FILE_MODE))
        .map_err(|e| failed("setting the mode of", e))?;
    file.write_all(token.as_bytes())
        .and_then(|()| file.write_all(b"\n"))
        .and_then(|()| file.sync_all())
        .map_err(|e| failed("writing", e))
}

/// What became of the token a session's `Start` was answered with.
#[derive(Debug, Clone)]
pub(crate) struct Issued {
    /// The token the portal issued. Absent when its answer held none.
    pub token: Option<Fingerprint>,
    /// Whether the token issued is the one that was sent. Absent unless both
    /// were there.
    pub same_as_sent: Option<bool>,
    pub kept: Kept,
}

/// Where an issued token went.
#[derive(Debug, Clone)]
pub(crate) enum Kept {
    /// The portal issued none.
    NothingToKeep,
    /// It was written to the file the user named.
    Written,
    /// It could not be written, and is lost with this process.
    NotWritten(Fault),
    /// No file was named, so the token is lost with this process.
    NoFile,
}

/// Keep the token a session was answered with, where the user said to, and
/// say what was done with it.
///
/// A token that was sent is used up by the portal whether or not a new one
/// comes back. When none does, the file is left as it is: Its token is
/// spent, and the capture says that none was issued in its place.
pub(crate) fn keep(persistence: &Persistence, issued: Option<&str>) -> Issued {
    let Some(token) = issued.filter(|token| !token.is_empty()) else {
        return Issued {
            token: None,
            same_as_sent: None,
            kept: Kept::NothingToKeep,
        };
    };
    let kept = match &persistence.file {
        Some(path) => match store(path, token) {
            Ok(()) => Kept::Written,
            Err(fault) => Kept::NotWritten(fault),
        },
        None => Kept::NoFile,
    };
    Issued {
        token: Some(Fingerprint::of(token)),
        same_as_sent: persistence.token.as_deref().map(|sent| sent == token),
        kept,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "4f0c2f0e-7d0c-4f43-9d0c-0c8f0e2a6b11";

    /// A directory of this test's own, beside the test program: In the
    /// build's target directory, and nowhere a system keeps temporary files.
    fn scratch(name: &str) -> PathBuf {
        let beside = std::env::current_exe().unwrap();
        let dir = beside
            .parent()
            .unwrap()
            .join(format!("dsi-token-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_token_is_written_for_its_owner_alone_and_read_back_whole() {
        let dir = scratch("store");
        let path = dir.join("cast.token");
        assert_eq!(read(&path).unwrap(), None, "no file is no token");

        store(&path, TOKEN).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(read(&path).unwrap().as_deref(), Some(TOKEN));

        // A file that was there and open to others is closed before the
        // token goes into it.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        store(&path, "next").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(read(&path).unwrap().as_deref(), Some("next"));

        std::fs::write(&path, "  \n").unwrap();
        assert_eq!(read(&path).unwrap(), None, "an empty file is no token");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_capture_gets_the_tokens_length_and_hash_and_never_its_text() {
        let print = Fingerprint::of(TOKEN);
        assert_eq!(print.length, 36);
        assert_eq!(print.sha256.len(), 64);
        assert_ne!(print.sha256, Fingerprint::of("another").sha256);

        let persistence = Persistence {
            mode: UNTIL_REVOKED,
            token: Some(TOKEN.to_owned()),
            file: None,
        };
        assert_eq!(persistence.sent(), Some(print));
        let logged = format!("{persistence:?}");
        assert!(!logged.contains(TOKEN), "{logged}");
        assert!(persistence.asks_anything());
        assert!(!Persistence::none().asks_anything());
    }

    #[test]
    fn an_issued_token_is_kept_in_the_file_or_said_to_be_lost() {
        let nothing = keep(&Persistence::none(), None);
        assert!(nothing.token.is_none());
        assert!(matches!(nothing.kept, Kept::NothingToKeep));
        assert!(matches!(
            keep(&Persistence::none(), Some("")).kept,
            Kept::NothingToKeep
        ));

        let unkept = keep(&Persistence::none(), Some(TOKEN));
        assert!(matches!(unkept.kept, Kept::NoFile));
        assert_eq!(unkept.same_as_sent, None);

        let dir = scratch("keep");
        let path = dir.join("rd.token");
        let persistence = Persistence {
            mode: WHILE_RUNNING,
            token: Some("spent".to_owned()),
            file: Some(path.clone()),
        };
        let kept = keep(&persistence, Some(TOKEN));
        assert!(matches!(kept.kept, Kept::Written));
        assert_eq!(kept.same_as_sent, Some(false));
        assert_eq!(read(&path).unwrap().as_deref(), Some(TOKEN));

        // A file that cannot be written is a fault of the keeping, and the
        // session goes on.
        let nowhere = Persistence {
            file: Some(dir.join("no-such-directory").join("x.token")),
            ..persistence
        };
        assert!(matches!(
            keep(&nowhere, Some(TOKEN)).kept,
            Kept::NotWritten(_)
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
