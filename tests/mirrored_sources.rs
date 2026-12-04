//! The files another toolkit mirrors, held to what lets them be copied whole.
//!
//! `docs/reference/mirrored-sources.md` says which files they are and what
//! the property is. The other toolkit copies each file as it stands at a
//! named commit and never edits the copy, so a file here that leans on
//! something only this crate has would not build there.

use std::path::PathBuf;

/// The mirrored files, by the name of the module each is.
const MIRRORED: &[&str] = &[
    "record",
    "timing",
    "capture",
    "capture_stream",
    "fault",
    "help_core",
];

fn source(module: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join(format!("{module}.rs"));
    std::fs::read_to_string(&path).unwrap_or_else(|fault| panic!("{}: {fault}", path.display()))
}

/// A source file with its comments taken out, in two forms: With what its
/// string literals hold, which is what a word a person reads is searched in,
/// and with every literal emptied, which is what a path is searched in.
struct Code {
    with_literals: String,
    without_literals: String,
}

impl Code {
    fn of(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let mut code = Self {
            with_literals: String::new(),
            without_literals: String::new(),
        };
        let mut at = 0;
        while at < chars.len() {
            let rest = &chars[at..];
            at += if rest.starts_with(&['/', '/']) {
                rest.iter().position(|c| *c == '\n').unwrap_or(rest.len())
            } else if rest.starts_with(&['/', '*']) {
                block_comment(rest)
            } else if let Some(length) = string_literal(rest).or_else(|| char_literal(rest)) {
                code.with_literals.extend(&rest[..length]);
                code.without_literals.push_str("\"\"");
                length
            } else {
                code.with_literals.push(rest[0]);
                code.without_literals.push(rest[0]);
                1
            };
        }
        code
    }
}

/// The length of the block comment `rest` begins with. They nest.
fn block_comment(rest: &[char]) -> usize {
    let mut depth = 0;
    let mut at = 0;
    while at < rest.len() {
        if rest[at..].starts_with(&['/', '*']) {
            depth += 1;
            at += 2;
        } else if rest[at..].starts_with(&['*', '/']) {
            depth -= 1;
            at += 2;
            if depth == 0 {
                break;
            }
        } else {
            at += 1;
        }
    }
    at
}

/// The length of the string literal `rest` begins with, plain, byte or raw.
fn string_literal(rest: &[char]) -> Option<usize> {
    let prefix = rest
        .iter()
        .take_while(|c| matches!(c, 'b' | 'r' | 'c'))
        .count();
    let raw = rest[..prefix].contains(&'r');
    let hashes = rest[prefix..].iter().take_while(|c| **c == '#').count();
    if (hashes > 0 && !raw) || rest.get(prefix + hashes) != Some(&'"') {
        return None;
    }
    let mut at = prefix + hashes + 1;
    while at < rest.len() {
        if rest[at] == '\\' && !raw {
            at += 2;
        } else if rest[at] == '"' && rest[at + 1..].iter().take(hashes).all(|c| *c == '#') {
            return Some(at + 1 + hashes);
        } else {
            at += 1;
        }
    }
    Some(rest.len())
}

/// The length of the character literal `rest` begins with. A quote that
/// begins a lifetime is none.
fn char_literal(rest: &[char]) -> Option<usize> {
    if rest.first() != Some(&'\'') {
        return None;
    }
    if rest.get(1) == Some(&'\\') {
        return rest[2..].iter().position(|c| *c == '\'').map(|end| end + 3);
    }
    (rest.get(2) == Some(&'\'')).then_some(3)
}

/// The text between the parenthesis at `open` and the one that closes it.
fn inside_parentheses(code: &str, open: usize) -> &str {
    let mut depth = 0;
    for (at, c) in code[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return &code[open + 1..open + at];
                }
            }
            _ => {}
        }
    }
    &code[open + 1..]
}

/// Every condition of the build a file's code states: The inside of each
/// `cfg(...)`, `cfg_attr(...)` and `cfg!(...)`.
fn build_conditions(code: &str) -> Vec<&str> {
    let mut found = Vec::new();
    for (at, _) in code.match_indices("cfg") {
        let before = code[..at].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let after = &code[at + 3..];
        let name_ends = after.strip_prefix("_attr").map_or(0, |_| "_attr".len());
        let after_name = after[name_ends..].trim_start_matches('!').trim_start();
        if after_name.starts_with('(') {
            let open = code.len() - after_name.len();
            found.push(inside_parentheses(code, open));
        }
    }
    found
}

fn names_a_feature(condition: &str) -> bool {
    condition
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|word| word == "feature")
}

/// The external crates a mirrored file may name. The other toolkit depends
/// on these and on no other crate these files could need.
const ALLOWED_CRATES: &[&str] = &["anyhow", "serde", "serde_json", "chrono", "rustix"];

/// A crate one file may name beyond [`ALLOWED_CRATES`]: The help's check of a
/// registry against the argument parser reads the parser's command tree.
const ALSO_ALLOWED_IN: &[(&str, &str)] = &[("help_core", "clap")];

/// What a path may begin with that is neither a crate nor a module: The
/// language's own roots, its primitive types, and the lint tool an attribute
/// names.
const LANGUAGE_ROOTS: &[&str] = &[
    "std", "core", "alloc", "crate", "self", "super", "u8", "u16", "u32", "u64", "u128", "usize",
    "i8", "i16", "i32", "i64", "i128", "isize", "f32", "f64", "str", "char", "bool", "clippy",
];

/// The first segment of every path in a file's code that begins with a
/// lowercase name, each once. A name that begins with a capital is a type.
fn path_heads(code: &str) -> Vec<&str> {
    let mut heads: Vec<&str> = Vec::new();
    for (at, _) in code.match_indices("::") {
        let before = &code[..at];
        let start = before
            .rfind(|c: char| !c.is_alphanumeric() && c != '_')
            .map_or(0, |end| end + 1);
        let head = &before[start..];
        let continues_a_path = before[..start].ends_with("::");
        // `collect::<Vec<_>>()` names a method's type and begins no path.
        let names_a_type_argument = code[at + 2..].starts_with('<');
        let lowercase = head
            .chars()
            .next()
            .is_some_and(|c| c.is_lowercase() || c == '_');
        if !continues_a_path && !names_a_type_argument && lowercase && !heads.contains(&head) {
            heads.push(head);
        }
    }
    heads
}

/// The module named after each `crate::` in a file's code.
fn crate_paths(code: &str) -> Vec<&str> {
    code.match_indices("crate::")
        .map(|(at, found)| {
            let after = &code[at + found.len()..];
            let end = after
                .find(|c: char| !c.is_alphanumeric() && c != '_')
                .unwrap_or(after.len());
            &after[..end]
        })
        .collect()
}

/// Every name a file's `use` declarations bring in from a root it may use,
/// which a path in it may then begin with (`use std::fmt;`, then `fmt::`).
fn imported_names<'a>(code: &'a str, module: &str) -> Vec<&'a str> {
    let mut names = Vec::new();
    for (at, found) in code.match_indices("use ") {
        let declared_here = code[..at]
            .chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace() || c == '{' || c == ')');
        let declaration = &code[at + found.len()..];
        let declaration = &declaration[..declaration.find(';').unwrap_or(declaration.len())];
        let mut words = declaration
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|word| !word.is_empty());
        let root = words.next().unwrap_or_default();
        let from_an_allowed_root = LANGUAGE_ROOTS.contains(&root)
            || ALLOWED_CRATES.contains(&root)
            || ALSO_ALLOWED_IN.contains(&(module, root));
        if declared_here && from_an_allowed_root {
            names.extend(words);
        }
    }
    names
}

/// The modules a file declares itself, which a path in it may begin with.
fn own_modules(code: &str) -> Vec<&str> {
    code.match_indices("mod ")
        .filter(|(at, _)| {
            !code[..*at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
        })
        .map(|(at, found)| {
            let after = &code[at + found.len()..];
            let end = after
                .find(|c: char| !c.is_alphanumeric() && c != '_')
                .unwrap_or(after.len());
            &after[..end]
        })
        .collect()
}

/// Words of this toolkit's subject, the desktop: The words its own category
/// labels are made of (`help::Category`), the two programs a session's audio
/// and video graph is read with, and the names of its three programs. The
/// second toolkit is about something else, so code it shares says none of
/// them. Each is looked for in a file's code and literals in lowercase, as a
/// part of a longer word too.
const DESKTOP_WORDS: &[&str] = &[
    "desktop",
    "xdg",
    "portal",
    "pipewire",
    "pw-dump",
    "pw-profiler",
    "compositor",
    "wayland",
    "libei",
    "inputcapture",
    "screencast",
    "screencopy",
    "pixel",
    "wlr",
    "clipboard",
    "data-control",
    "wl_output",
    "kde",
    "mutter",
    "kscreen",
    "dsisee",
    "dsido",
    "dsitell",
];

/// The places where a mirrored file says such a word and has to: The word is
/// a member of the capture format or a value in it, or the code around it
/// reads such a member, so taking it out would change what a stored capture
/// is. Each is listed with how often the file says it, so that one more is
/// found. `docs/reference/mirrored-sources.md` says what each is.
const IN_THE_FORMAT: &[(&str, &str, usize)] = &[
    // `ClockSource::CompositorMonotonic`, the clock name `compositor_monotonic`
    // of a stamp, and the wording of `OneClock`, the one check that sets a
    // time of that clock against an arrival.
    ("timing", "compositor", 11),
    // `Need::WaylandSocket` with its label, and the member `wayland_display`
    // of a capture's environment.
    ("capture", "wayland", 7),
    // The member `xdg_runtime_dir` of a capture's environment.
    ("capture", "xdg", 2),
    // The labels of `Need::PwDump` and `Need::PwProfiler`.
    ("capture", "pw-dump", 1),
    ("capture", "pw-profiler", 1),
    // `PixelReading`, the member `pixel_reading` of a capture's header and of
    // a record, and the test that adds its figures up.
    ("capture", "pixel", 18),
    // That test's records, which come from a capture route by its name.
    ("capture", "wlr", 2),
    ("capture", "screencopy", 2),
    // The wording of the permission dialog's gate in `help <command>`, which
    // the three programs here printed before the file was shared.
    ("help_core", "desktop", 1),
];

#[test]
fn no_mirrored_file_reaches_a_module_that_is_not_mirrored() {
    let mut found = Vec::new();
    for module in MIRRORED {
        let code = Code::of(&source(module)).without_literals;
        for named in crate_paths(&code) {
            if !MIRRORED.contains(&named) {
                found.push(format!("src/{module}.rs: crate::{named}"));
            }
        }
        if code.contains("super::super") {
            found.push(format!("src/{module}.rs: super::super"));
        }
    }
    assert!(
        found.is_empty(),
        "A mirrored file may use another mirrored file and nothing else of this crate:\n{}",
        found.join("\n")
    );
}

#[test]
fn no_mirrored_file_names_a_crate_outside_the_allowed_list() {
    let mut found = Vec::new();
    for module in MIRRORED {
        let code = Code::of(&source(module)).without_literals;
        let own = own_modules(&code);
        let imported = imported_names(&code, module);
        for head in path_heads(&code) {
            let allowed = LANGUAGE_ROOTS.contains(&head)
                || ALLOWED_CRATES.contains(&head)
                || ALSO_ALLOWED_IN.contains(&(module, head))
                || imported.contains(&head)
                || own.contains(&head);
            if !allowed {
                found.push(format!("src/{module}.rs: {head}::"));
            }
        }
        assert!(!code.contains("extern crate"), "src/{module}.rs");
    }
    assert!(
        found.is_empty(),
        "A mirrored file may name these crates and no other: {ALLOWED_CRATES:?}\n{}",
        found.join("\n")
    );
}

#[test]
fn no_mirrored_file_says_a_word_of_the_desktop_outside_the_format() {
    let mut found = Vec::new();
    for module in MIRRORED {
        // `org.freedesktop` begins a bus name and is no word of the desktop.
        let code = Code::of(&source(module))
            .with_literals
            .to_lowercase()
            .replace("freedesktop", "");
        for word in DESKTOP_WORDS {
            let said = code.matches(word).count();
            let expected = IN_THE_FORMAT
                .iter()
                .find(|(file, listed, _)| file == module && listed == word)
                .map_or(0, |(_, _, times)| *times);
            if said != expected {
                found.push(format!(
                    "src/{module}.rs says `{word}` {said} times in code, and {expected} are listed"
                ));
            }
        }
    }
    for (file, word, _) in IN_THE_FORMAT {
        assert!(MIRRORED.contains(file), "{file}");
        assert!(DESKTOP_WORDS.contains(word), "{word}");
    }
    assert!(
        found.is_empty(),
        "Code another toolkit shares names nothing of the desktop. A word that is a member \
         of the capture format is listed in IN_THE_FORMAT with its count:\n{}",
        found.join("\n")
    );
}

/// The reference page names the same files and the same crates, so the page
/// the other toolkit's script is written from cannot fall behind this test.
#[test]
fn the_reference_page_lists_what_this_test_holds() {
    let page = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs/reference/mirrored-sources.md"),
    )
    .unwrap();
    let rows: Vec<&str> = page
        .lines()
        .filter_map(|line| line.strip_prefix("| `src/"))
        .filter_map(|row| row.split_once(".rs`").map(|(module, _)| module))
        .collect();
    assert_eq!(rows, MIRRORED);

    let crates = page
        .lines()
        .find_map(|line| line.strip_prefix("**External crates allowed:** "))
        .expect("the page has a line that lists the crates");
    let listed: Vec<&str> = crates.split('`').skip(1).step_by(2).collect();
    let mut allowed: Vec<&str> = ALLOWED_CRATES.to_vec();
    allowed.extend(ALSO_ALLOWED_IN.iter().map(|(_, name)| *name));
    assert_eq!(listed, allowed);

    for word in DESKTOP_WORDS {
        assert!(
            page.contains(&format!("`{word}`")),
            "the page does not list `{word}`"
        );
    }
}

#[test]
fn no_mirrored_file_puts_an_item_behind_a_build_feature() {
    let mut found = Vec::new();
    for module in MIRRORED {
        let code = Code::of(&source(module));
        for condition in build_conditions(&code.without_literals) {
            if names_a_feature(condition) {
                found.push(format!("src/{module}.rs: cfg({condition})"));
            }
        }
    }
    assert!(
        found.is_empty(),
        "A mirrored file is built in a crate that has none of this crate's features:\n{}",
        found.join("\n")
    );
}

#[test]
fn comments_and_literals_are_told_from_code() {
    let code = Code::of(
        "// a comment with crate::lens\n\
         /* a block /* nested */ still */ let a: &'static str = \"text // kept\";\n\
         let b = r#\"raw \"quoted\" crate::x\"#; let c = '\\''; let d = '\"';\n\
         fn f<'a>(x: &'a str) {} /// doc\n",
    );
    assert!(!code.with_literals.contains("comment"));
    assert!(!code.with_literals.contains("nested"));
    assert!(!code.with_literals.contains("doc"));
    assert!(code.with_literals.contains("text // kept"));
    assert!(code.with_literals.contains("raw \"quoted\" crate::x"));
    assert!(!code.without_literals.contains("kept"));
    assert!(!code.without_literals.contains("crate::x"));
    assert!(code.without_literals.contains("fn f<'a>(x: &'a str) {}"));
    assert!(code.without_literals.contains("&'static str"));
}

#[test]
fn a_feature_is_found_in_each_form_a_condition_takes() {
    let gated = "#[cfg(any(test, feature = \"\"))] fn a() {}\n\
                 #[cfg_attr(feature = \"\", derive(Debug))] struct B;\n\
                 fn c() -> bool { cfg!(feature = \"\") }\n\
                 #[cfg(test)] mod tests {}\n\
                 #[cfg(target_os = \"\")] fn d(features: u8) {}\n";
    let conditions = build_conditions(gated);
    assert_eq!(conditions.len(), 5, "{conditions:?}");
    let with_feature: Vec<bool> = conditions.iter().map(|c| names_a_feature(c)).collect();
    assert_eq!(with_feature, vec![true, true, true, false, false]);
}

#[test]
fn a_path_is_read_by_its_first_segment() {
    let code = "use serde::{Deserialize}; use crate::timing::{self, Stamp};\n\
                fn f() { timing::now(); std::fs::read(\"\"); Self::A; Native::Str; \
                tokio::spawn(x); <T as fmt::Display>::fmt(); a::b::c(); }\n\
                mod tests { use super::*; }";
    assert_eq!(
        path_heads(code),
        vec![
            "serde", "crate", "timing", "std", "tokio", "fmt", "a", "super"
        ]
    );
    assert_eq!(crate_paths(code), vec!["timing"]);
    assert_eq!(own_modules(code), vec!["tests"]);
    let imported = imported_names(code, "record");
    assert!(imported.contains(&"timing") && imported.contains(&"Deserialize"));
    assert!(!imported_names("use tokio::sync::mpsc;", "record").contains(&"mpsc"));
    assert!(imported_names("use clap::Command;", "help_core").contains(&"Command"));
    assert_eq!(
        path_heads("x.iter().sum::<u64>(); y.collect::<Vec<_>>();"),
        Vec::<&str>::new()
    );
}
