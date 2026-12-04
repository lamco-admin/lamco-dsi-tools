//! What a built-in table assumes about a compositor's libei support.
//!
//! This is not an observation and is never to be shown as one. The table is
//! keyed on a compositor's name and returns a level that somebody once wrote
//! down. Every output of it carries the words "assumed from a built-in table"
//! and the basis of the entry, and where no basis can be found in this
//! repository's documents, it says that. What a compositor's libei support
//! is on a given machine is found by `dsisee eis probe`, which observes it.

use serde::Serialize;

/// Said with every use of the table.
pub(crate) const LABEL: &str = "assumed from a built-in table keyed on the compositor's name; \
                                not an observation of this machine";

const NO_BASIS: &str = "No basis for this entry was found in this repository's documents.";

/// Why the Mutter entry no longer makes a claim.
const MUTTER_WITHDRAWN: &str = "Withdrawn on 2026-11-26. The closing it described was this \
                                instrument's own doing: It took its subscription to the portal \
                                session's Closed signal for the signal, and ended the session about \
                                a millisecond after the handshake. No observation of Mutter closing \
                                the socket remains.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AssumedLevel {
    Full,
    /// The table had an entry and its basis turned out to be wrong. It is kept
    /// so that the withdrawal is stated, and it assumes nothing.
    Withdrawn,
    /// The table has no entry for the compositor.
    NoEntry,
}

/// The table's answer for one compositor, with what it rests on.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct AssumedEisSupport {
    /// Always [`LABEL`]: it travels with the value so that no output can show
    /// one without the other.
    pub label: &'static str,
    /// The name the table was asked about.
    pub compositor: String,
    pub level: AssumedLevel,
    /// What the table's entry claims, in its own words.
    pub claim: &'static str,
    /// Where the claim comes from, or that no source was found.
    pub basis: &'static str,
}

/// Look a compositor up in the table.
pub(crate) fn assumed_for(compositor: &str) -> AssumedEisSupport {
    let (level, claim, basis) = match compositor {
        "KWin" => (
            AssumedLevel::Full,
            "the libei socket stays open and works",
            NO_BASIS,
        ),
        "Mutter" => (
            AssumedLevel::Withdrawn,
            "nothing is assumed; an earlier entry said the libei socket closes after the first \
             devices are set up, on Mutter versions 46 to 49",
            MUTTER_WITHDRAWN,
        ),
        _ => (
            AssumedLevel::NoEntry,
            "the table has no entry for this compositor",
            "There is nothing to base an assumption on.",
        ),
    };
    AssumedEisSupport {
        label: LABEL,
        compositor: compositor.to_owned(),
        level,
        claim,
        basis,
    }
}

/// The assumption as text, with its label first.
pub(crate) fn print(assumed: &AssumedEisSupport) {
    println!("libei support, {}:", assumed.label);
    println!(
        "  for {}: {} ({})",
        assumed.compositor,
        match assumed.level {
            AssumedLevel::Full => "full",
            AssumedLevel::Withdrawn => "entry withdrawn",
            AssumedLevel::NoEntry => "no entry",
        },
        assumed.claim
    );
    println!("  basis: {}", assumed.basis);
    println!("  `dsisee eis probe` observes what this machine does.");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_answer_carries_the_label_and_a_basis() {
        for compositor in ["KWin", "Mutter", "Sway", ""] {
            let assumed = assumed_for(compositor);
            assert!(assumed.label.starts_with("assumed from a built-in table"));
            assert_ne!(assumed.basis, "");
            let json = serde_json::to_value(&assumed).unwrap();
            assert_eq!(json["label"], LABEL);
        }
    }

    #[test]
    fn the_kwin_entry_says_that_no_basis_was_found() {
        assert_eq!(assumed_for("KWin").level, AssumedLevel::Full);
        assert!(assumed_for("KWin").basis.starts_with("No basis"));
    }

    #[test]
    fn the_mutter_entry_is_withdrawn_and_says_why() {
        // It rested on captures in which the instrument closed the session
        // itself, so it claims nothing now and says what happened.
        let mutter = assumed_for("Mutter");
        assert_eq!(mutter.level, AssumedLevel::Withdrawn);
        assert!(mutter.claim.starts_with("nothing is assumed"));
        assert!(mutter.basis.starts_with("Withdrawn on 2026-11-26"));
        assert!(mutter.basis.contains("instrument's own doing"));
        assert_eq!(serde_json::to_value(mutter.level).unwrap(), "withdrawn");
    }

    #[test]
    fn a_compositor_outside_the_table_has_no_entry_and_not_a_verdict() {
        let assumed = assumed_for("Hyprland");
        assert_eq!(assumed.level, AssumedLevel::NoEntry);
        assert_eq!(serde_json::to_value(assumed.level).unwrap(), "no_entry");
    }
}
