//! `unsafe` code is in one place in this repository: The helper crate that
//! maps a DMA-BUF. This package forbids it, which the compiler holds every
//! build to. What is held here is that the lint stays as it is, that the
//! helper keeps the lints that make each unsafe block state its argument,
//! and that the keyword stands nowhere in this package's code, so that a
//! change that lifts the lint for a module is seen for what it is.
//!
//! A package of this crate holds neither the helper's directory nor the
//! workspace table, which cargo takes out of a packaged manifest, and a
//! distribution builds and tests from such a package. There, and only there,
//! what is checked of the helper and of the workspace prints a `NOT RUN` line
//! and passes, and what is checked of this package runs as everywhere. In the
//! repository nothing is left out: A manifest with a workspace table, or a
//! helper directory beside it, holds this test to all of it.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

const HELPER: &str = "crates/lamco-dmabuf-read";

/// Whether the tree this test is built from is a package of this crate alone:
/// Its manifest has no workspace table and the helper is not beside it. One of
/// the two is enough for the tree to be held to both.
fn package_alone(manifest: &str) -> bool {
    table(manifest, "[workspace]").is_empty() && !root().join(HELPER).exists()
}

/// The Rust files under a directory.
fn rust_files(directory: &Path, found: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

/// The length of the raw string that begins at `at` (`r"`, `r#"` and so on,
/// or the same after a `b`), or nothing when none begins there.
fn raw_string_at(text: &[u8], at: usize) -> Option<usize> {
    let mut next = at;
    if text.get(next) == Some(&b'b') {
        next += 1;
    }
    if text.get(next) != Some(&b'r') {
        return None;
    }
    next += 1;
    let hashes = text[next..]
        .iter()
        .take_while(|byte| **byte == b'#')
        .count();
    next += hashes;
    if text.get(next) != Some(&b'"') {
        return None;
    }
    next += 1;
    loop {
        let quote = next + text[next..].iter().position(|byte| *byte == b'"')?;
        let closing = &text[quote + 1..];
        if closing.len() >= hashes && closing[..hashes].iter().all(|byte| *byte == b'#') {
            return Some(quote + 1 + hashes - at);
        }
        next = quote + 1;
    }
}

/// Rust source with its comments, string literals and character literals
/// blanked out, so that what is left is code. Line breaks stay where they
/// were.
fn code_of(source: &str) -> String {
    let text = source.as_bytes();
    let mut code = Vec::with_capacity(text.len());
    let blank = |code: &mut Vec<u8>, bytes: &[u8]| {
        code.extend(
            bytes
                .iter()
                .map(|byte| if *byte == b'\n' { b'\n' } else { b' ' }),
        );
    };
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let after_word = at > 0 && (text[at - 1].is_ascii_alphanumeric() || text[at - 1] == b'_');
        let skipped = if rest.starts_with(b"//") {
            rest.iter()
                .position(|byte| *byte == b'\n')
                .unwrap_or(rest.len())
        } else if rest.starts_with(b"/*") {
            let mut depth = 0usize;
            let mut end = 0;
            while end < rest.len() {
                if rest[end..].starts_with(b"/*") {
                    depth += 1;
                    end += 2;
                } else if rest[end..].starts_with(b"*/") {
                    depth -= 1;
                    end += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    end += 1;
                }
            }
            end
        } else if let Some(length) = raw_string_at(text, at).filter(|_| !after_word) {
            length
        } else if rest[0] == b'"' {
            let mut end = 1;
            while end < rest.len() && rest[end] != b'"' {
                end += if rest[end] == b'\\' { 2 } else { 1 };
            }
            (end + 1).min(rest.len())
        } else if rest[0] == b'\'' && rest.len() > 2 && rest[1] == b'\\' {
            // An escaped character literal, which may hold a quote.
            3 + rest[3..]
                .iter()
                .position(|byte| *byte == b'\'')
                .map_or(0, |close| close + 1)
        } else if rest[0] == b'\'' && rest.len() > 2 && rest[2] == b'\'' {
            3
        } else {
            code.push(rest[0]);
            at += 1;
            continue;
        };
        blank(&mut code, &rest[..skipped]);
        at += skipped;
    }
    String::from_utf8_lossy(&code).into_owned()
}

/// The lines of a file's code that hold the keyword as a word of its own.
fn lines_with_the_keyword(source: &str) -> Vec<usize> {
    let keyword = concat!("un", "safe");
    code_of(source)
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .any(|word| word == keyword)
        })
        .map(|(index, _)| index + 1)
        .collect()
}

/// The lines of a manifest's table, without its comments.
fn table<'a>(manifest: &'a str, header: &str) -> Vec<&'a str> {
    manifest
        .lines()
        .skip_while(|line| line.trim() != header)
        .skip(1)
        .take_while(|line| !line.trim_start().starts_with('['))
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect()
}

#[test]
fn the_scanner_sees_the_keyword_in_code_and_not_in_words_about_it() {
    let keyword = concat!("un", "safe");
    let in_code = format!(
        "fn f() {{\n    // {keyword} is forbidden here\n    let said = \"{keyword} {{\";\n    \
         let raw = r#\"an \"{keyword}\" block\"#;\n    let quote = '\"';\n    /* {keyword} \
         /* nested {keyword} */ still a comment */\n    {keyword} {{ g() }}\n}}\n{keyword} fn h() \
         {{}}\nlet {keyword}_name = 1;\n"
    );
    // The block on line 7 and the function on line 9, and nothing a comment,
    // a string or a longer name holds.
    assert_eq!(lines_with_the_keyword(&in_code), [7, 9]);
    assert_eq!(
        lines_with_the_keyword(&format!("#[{keyword}(no_mangle)]\nextern \"C\" {{}}\n")),
        [1]
    );
    assert_eq!(
        lines_with_the_keyword("let lifetime: &'a str = \"\";\n"),
        Vec::<usize>::new()
    );
}

#[test]
fn this_package_forbids_the_keyword_and_holds_none() {
    let manifest = std::fs::read_to_string(root().join("Cargo.toml")).unwrap();
    assert!(
        table(&manifest, "[lints.rust]").contains(&concat!("un", "safe_code = \"forbid\"")),
        "the main package's Cargo.toml no longer forbids it under [lints.rust]"
    );
    // The workspace is this package and the helper, and no other.
    if package_alone(&manifest) {
        println!(
            "NOT RUN: the workspace's members, since this is a package of the crate alone, \
             whose manifest has no workspace table"
        );
    } else {
        assert!(
            table(&manifest, "[workspace]")
                .contains(&"members = [\".\", \"crates/lamco-dmabuf-read\"]"),
            "the workspace has a member this test does not know of"
        );
    }

    let mut files = Vec::new();
    for directory in ["src", "tests"] {
        rust_files(&root().join(directory), &mut files);
    }
    assert!(files.len() > 100, "the sources were not found");
    let mut found = Vec::new();
    for file in &files {
        let source = std::fs::read_to_string(file).unwrap();
        // Nothing lifts the lint for a part of the package either.
        let lifted = code_of(&source).contains(concat!("un", "safe_code"));
        for line in lines_with_the_keyword(&source) {
            found.push(format!("{}:{line}", file.display()));
        }
        if lifted {
            found.push(format!("{}: names the lint", file.display()));
        }
    }
    assert_eq!(
        found,
        Vec::<String>::new(),
        "the keyword stands outside the helper crate"
    );
}

#[test]
fn the_helper_is_where_it_is_and_every_block_of_it_states_its_argument() {
    if package_alone(&std::fs::read_to_string(root().join("Cargo.toml")).unwrap()) {
        println!(
            "NOT RUN: the helper's lints and its SAFETY arguments, since {HELPER} is not beside \
             this manifest: This is a package of the crate alone"
        );
        return;
    }
    let helper = root().join(HELPER);
    let manifest = std::fs::read_to_string(helper.join("Cargo.toml")).unwrap();
    let rust = table(&manifest, "[lints.rust]");
    assert!(rust.contains(&concat!("un", "safe_op_in_unsafe_fn = \"deny\"")));
    let clippy = table(&manifest, "[lints.clippy]");
    for lint in [
        concat!("undocumented_un", "safe_blocks = \"deny\""),
        concat!("multiple_un", "safe_ops_per_block = \"deny\""),
    ] {
        assert!(clippy.contains(&lint), "the helper no longer sets {lint}");
    }
    // It depends on nothing but the crate that has the system calls.
    assert_eq!(
        table(&manifest, "[dependencies]"),
        ["rustix = { version = \"1\", features = [\"mm\", \"fs\"] }"]
    );

    let source = std::fs::read_to_string(helper.join("src/lib.rs")).unwrap();
    let lines: Vec<&str> = source.lines().collect();
    let with_keyword = lines_with_the_keyword(&source);
    assert!(!with_keyword.is_empty(), "the helper holds the mapping");
    // Each block has its comment in the lines just above it. Clippy holds
    // the helper to that too; this says it where the rule is read.
    let keyword = concat!("un", "safe");
    for line in with_keyword {
        let text = lines[line - 1];
        let is_block = text.contains(&format!("{keyword} {{")) || text.contains("unsafe impl");
        if !is_block {
            continue;
        }
        let stated = (2..40).any(|above| {
            line > above && lines[line - above].trim_start().starts_with("// SAFETY:")
        });
        assert!(
            stated,
            "line {line} of the helper states no SAFETY argument"
        );
    }
}
