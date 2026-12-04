//! `PipeWire`, read through its own programs.
//!
//! The graph comes from `pw-dump` and driver timing from `pw-profiler`. Both
//! are run here and nowhere else, so the three ways each can fall short (not
//! installed, exited with an error, printed something unreadable) are told
//! apart once, as [`ProgramFault`] variants.

use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;

use super::program::{self, ProgramFault};
use crate::timing;

pub(crate) const DUMP_PROGRAM: &str = "pw-dump";
pub(crate) const PROFILER_PROGRAM: &str = "pw-profiler";

/// The graph as `pw-dump` printed it, and what had to be left out of its
/// output for it to be read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Dump {
    pub objects: Vec<Value>,
    /// Present when the output was not valid JSON as printed.
    pub repair: Option<DumpRepair>,
}

/// What was wrong with a dump, and what was skipped to read the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DumpRepair {
    /// The JSON parser's error for the output as printed. It names the line
    /// and column of the first fault.
    pub parse_error: String,
    pub skipped: Vec<SkippedValue>,
}

/// A value inside an object that had no key in front of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SkippedValue {
    /// The line of the output it starts on, counted from one.
    pub line: usize,
    /// Which element of the dump's array it is inside, counted from zero.
    pub object_index: usize,
    /// The value as printed, shortened when long.
    pub text: String,
}

/// Every object in the graph, as `pw-dump` printed it.
pub(crate) async fn dump() -> Result<Dump, ProgramFault> {
    let output = program::run(DUMP_PROGRAM, &[]).await?;
    parse_dump(&output.stdout)
}

/// Read `pw-dump` output: one JSON array of objects.
///
/// `pw-dump` 1.4.9 has been seen to print, inside a `params` object, values
/// with no key: `"Tag": [ ],` followed by `[ ],` and `[ ]`. That is not JSON,
/// and one such object used to cost the whole graph. Output that fails to
/// parse is therefore read again with every keyless value in an object left
/// out. Nothing is put in their place and nothing else is changed, and the
/// caller is told what was skipped and where. Output that still does not
/// parse is unparseable, as before.
pub(crate) fn parse_dump(text: &str) -> Result<Dump, ProgramFault> {
    let strict = match serde_json::from_str::<Vec<Value>>(text) {
        Ok(objects) => {
            return Ok(Dump {
                objects,
                repair: None,
            });
        }
        Err(error) => error.to_string(),
    };
    let unparseable = |detail: String| ProgramFault::Unparseable {
        program: DUMP_PROGRAM.to_owned(),
        detail,
    };
    let (repaired, skipped) = without_keyless_members(text);
    if skipped.is_empty() {
        return Err(unparseable(strict));
    }
    match serde_json::from_str::<Vec<Value>>(&repaired) {
        Ok(objects) => Ok(Dump {
            objects,
            repair: Some(DumpRepair {
                parse_error: strict,
                skipped,
            }),
        }),
        Err(still) => Err(unparseable(format!(
            "{strict}; with {} keyless values left out it still does not parse: {still}",
            skipped.len()
        ))),
    }
}

/// How much of a skipped value is kept as text.
const SKIPPED_TEXT_LIMIT: usize = 120;

/// What encloses the text being read.
enum Scope {
    /// `expects_key` is true where the next thing has to be a member's name:
    /// after the opening brace and after each comma.
    Object {
        expects_key: bool,
    },
    Array,
}

/// The text with every value that stands where an object needs a key taken
/// out, and the list of those values.
///
/// This follows nesting and strings and nothing else. It does not validate:
/// The JSON parser reads the result and has the last word.
fn without_keyless_members(text: &str) -> (String, Vec<SkippedValue>) {
    let bytes = text.as_bytes();
    let mut kept = String::with_capacity(text.len());
    let mut skipped = Vec::new();
    let mut scopes: Vec<Scope> = Vec::new();
    let mut object_index = 0;
    let mut at = 0;
    // Every position sliced at is an ASCII byte, so each slice is whole text.
    while let Some(&byte) = bytes.get(at) {
        let expects_key = matches!(scopes.last(), Some(Scope::Object { expects_key: true }));
        if byte == b'"' {
            let end = end_of_string(bytes, at);
            kept.push_str(&text[at..end]);
            if let Some(Scope::Object { expects_key }) = scopes.last_mut() {
                *expects_key = false;
            }
            at = end;
            continue;
        }
        if expects_key && !byte.is_ascii_whitespace() && !matches!(byte, b'}' | b',') {
            let end = end_of_value(bytes, at);
            skipped.push(SkippedValue {
                line: 1 + text[..at].matches('\n').count(),
                object_index,
                text: shortened(text[at..end].trim_end()),
            });
            at = after_separator(bytes, end, &mut kept);
            continue;
        }
        match byte {
            b'{' => scopes.push(Scope::Object { expects_key: true }),
            b'[' => scopes.push(Scope::Array),
            b'}' | b']' => {
                scopes.pop();
            }
            b',' => {
                let outermost = scopes.len() == 1;
                match scopes.last_mut() {
                    Some(Scope::Object { expects_key }) => *expects_key = true,
                    Some(Scope::Array) if outermost => object_index += 1,
                    _ => {}
                }
            }
            _ => {}
        }
        let next = at + 1 + bytes[at + 1..].iter().take_while(|b| !b.is_ascii()).count();
        kept.push_str(&text[at..next]);
        at = next;
    }
    (kept, skipped)
}

fn shortened(value: &str) -> String {
    if value.chars().count() <= SKIPPED_TEXT_LIMIT {
        return value.to_owned();
    }
    let head: String = value.chars().take(SKIPPED_TEXT_LIMIT).collect();
    format!("{head}...")
}

/// Where the string that opens at `start` ends, one past its closing quote.
fn end_of_string(bytes: &[u8], start: usize) -> usize {
    let mut at = start + 1;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'\\' => at += 2,
            b'"' => return at + 1,
            _ => at += 1,
        }
    }
    bytes.len()
}

/// Where the value that starts at `start` ends: the matching bracket of an
/// array or object, or the next separator after a bare word or number.
fn end_of_value(bytes: &[u8], start: usize) -> usize {
    let mut depth = 0usize;
    let mut at = start;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'"' => {
                at = end_of_string(bytes, at);
                continue;
            }
            b'{' | b'[' => depth += 1,
            b'}' | b']' | b',' if depth == 0 => return at,
            b'}' | b']' => {
                depth -= 1;
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
        at += 1;
    }
    bytes.len()
}

/// Step over the comma that followed a skipped value. When there is none the
/// value was the object's last member, and the comma before it, already kept,
/// would now be left hanging, so that one is taken back.
fn after_separator(bytes: &[u8], end: usize, kept: &mut String) -> usize {
    let next = end
        + bytes[end..]
            .iter()
            .take_while(|b| b.is_ascii_whitespace())
            .count();
    if bytes.get(next) == Some(&b',') {
        return next + 1;
    }
    let content = kept.trim_end().len();
    if kept[..content].ends_with(',') {
        kept.replace_range(content - 1..content, "");
    }
    end
}

/// One object from the profiler, with when the instrument read it.
#[derive(Debug, Clone)]
pub(crate) struct ProfilerEntry {
    /// The instrument's clock when the text holding the end of this object
    /// came out of the pipe. The profiler writes through a buffer, so several
    /// entries can share one arrival time; the entry's own timestamps are the
    /// ones that say when a cycle happened.
    pub arrival_ns: u64,
    pub object: Value,
}

/// The option that makes the profiler print JSON on standard output.
const PROFILER_JSON_OPTION: &str = "-J";

/// Whether the profiler's own usage text lists the JSON option. The usage
/// lists each option as `-J, --json`.
fn usage_offers_json(usage: &str) -> bool {
    usage.lines().any(|line| {
        line.split([' ', ','])
            .any(|word| word == PROFILER_JSON_OPTION || word == "--json")
    })
}

/// The `PipeWire` version in a tool's `--version` output, from the line that
/// names the library it runs with.
fn linked_version(version_output: &str) -> Option<String> {
    version_output
        .lines()
        .find_map(|line| line.trim().strip_prefix("Linked with libpipewire "))
        .map(|version| version.trim().to_owned())
        .filter(|version| !version.is_empty())
}

/// Stop before running a profiler that cannot print JSON.
///
/// `pw-profiler` 1.0.5 has no `-J`: It exits with "invalid option" and offers
/// only a log file (`-o`, default `profiler.log`) written where it is run. That
/// form is not read here, since its layout is not something this code has been
/// checked against, and writing a file is not what a watcher does. So the
/// profiler is asked for its usage first, and one without the option is
/// reported as lacking it, with the version it gives. A profiler whose usage
/// cannot be read is run anyway: Nothing says it lacks the option.
async fn require_json_output() -> Result<(), ProgramFault> {
    let usage = match program::run(PROFILER_PROGRAM, &["--help"]).await {
        Ok(output) => format!("{}\n{}", output.stdout, output.stderr),
        Err(absent @ ProgramFault::Absent { .. }) => return Err(absent),
        Err(_) => return Ok(()),
    };
    if usage_offers_json(&usage) {
        return Ok(());
    }
    let version = program::run(PROFILER_PROGRAM, &["--version"])
        .await
        .ok()
        .and_then(|output| linked_version(&output.stdout));
    Err(ProgramFault::LacksOption {
        program: PROFILER_PROGRAM.to_owned(),
        option: PROFILER_JSON_OPTION.to_owned(),
        version,
    })
}

/// Run `pw-profiler -J` for `window` and return every object it printed.
///
/// The profiler prints until it is stopped, so the window ending is the normal
/// way out and its output is usually cut off mid-array. Objects are therefore
/// taken one at a time as their closing brace arrives, however many lines each
/// one spans.
///
/// `requested` is where the window is counted as one the command was asked
/// for, and where it is ended early: What was read until then comes back.
pub(crate) async fn profile(
    window: Duration,
    requested: &crate::cli::RequestedWindow,
) -> Result<Vec<ProfilerEntry>, ProgramFault> {
    require_json_output().await?;
    let mut child = Command::new(PROFILER_PROGRAM)
        .arg(PROFILER_JSON_OPTION)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| program::spawn_fault(PROFILER_PROGRAM, &e))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| ProgramFault::NotStarted {
            program: PROFILER_PROGRAM.to_owned(),
            reason: "its standard output could not be opened".to_owned(),
        })?;
    let mut lines = BufReader::new(stdout).lines();
    let mut splitter = ObjectSplitter::default();
    let mut texts: Vec<(u64, String)> = Vec::new();

    let window_end = requested.elapse(window);
    tokio::pin!(window_end);
    let exited_early = loop {
        tokio::select! {
            biased;
            () = &mut window_end => break false,
            line = lines.next_line() => match line {
                Ok(Some(line)) => {
                    let arrival_ns = timing::monotonic_now_ns();
                    texts.extend(splitter.push(&line).into_iter().map(|text| (arrival_ns, text)));
                    // A line break inside an object is whitespace to JSON, and
                    // the reader took it away.
                    splitter.push("\n");
                }
                Ok(None) | Err(_) => break true,
            },
        }
    };

    if exited_early {
        // The profiler stopped by itself, which it does when it cannot reach
        // the daemon. Its exit status says whether that was a failure.
        let status = child.wait().await.ok();
        if status.is_none_or(|s| !s.success()) {
            let mut stderr = String::new();
            if let Some(mut pipe) = child.stderr.take() {
                let _ = pipe.read_to_string(&mut stderr).await;
            }
            return Err(ProgramFault::ExitedNonZero {
                program: PROFILER_PROGRAM.to_owned(),
                code: status.and_then(|s| s.code()),
                stderr,
            });
        }
    } else {
        let _ = child.kill().await;
    }

    texts
        .into_iter()
        .map(|(arrival_ns, text)| {
            parse_profiler_object(&text).map(|object| ProfilerEntry { arrival_ns, object })
        })
        .collect()
}

/// Read one object the splitter cut out of the profiler's output.
pub(crate) fn parse_profiler_object(text: &str) -> Result<Value, ProgramFault> {
    serde_json::from_str::<Value>(text).map_err(|e| {
        let head: String = text.chars().take(80).collect();
        ProgramFault::Unparseable {
            program: PROFILER_PROGRAM.to_owned(),
            detail: format!("{e} in `{head}`"),
        }
    })
}

/// Cuts a stream of JSON text into its outermost objects.
///
/// The profiler's output is an array that is never closed, so it cannot be
/// parsed whole. This follows brace depth and string state across whatever
/// pieces the text arrives in, and gives back each `{...}` as its last brace
/// arrives. Text between objects (brackets, commas, line breaks) is dropped.
#[derive(Debug, Default)]
pub(crate) struct ObjectSplitter {
    current: String,
    depth: usize,
    in_string: bool,
    escaped: bool,
}

impl ObjectSplitter {
    /// Feed more text, and take the objects it completed.
    pub(crate) fn push(&mut self, text: &str) -> Vec<String> {
        let mut complete = Vec::new();
        for ch in text.chars() {
            if self.depth == 0 && ch != '{' {
                continue;
            }
            self.current.push(ch);
            if self.in_string {
                self.read_string_char(ch);
                continue;
            }
            match ch {
                '"' => self.in_string = true,
                '{' => self.depth += 1,
                '}' => {
                    self.depth -= 1;
                    if self.depth == 0 {
                        complete.push(std::mem::take(&mut self.current));
                    }
                }
                _ => {}
            }
        }
        complete
    }

    fn read_string_char(&mut self, ch: char) {
        if self.escaped {
            self.escaped = false;
        } else if ch == '\\' {
            self.escaped = true;
        } else if ch == '"' {
            self.in_string = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = include_str!("../../tests/fixtures/pw-dump.json");
    const PROFILER: &str = include_str!("../../tests/fixtures/pw-profiler-multiline.json");

    /// The usage text of `pw-profiler` 1.4.2.
    const USAGE_WITH_JSON: &str = "pw-profiler [options]
  -h, --help                            Show this help
      --version                         Show version
  -r, --remote                          Remote daemon name
  -o, --output                          Profiler output name (default \"profiler.log\")
  -J, --json                            Dump raw data as JSON
  -n, --iterations                      Collect this many samples
";

    /// The same text without the two options a 1.0 profiler does not have.
    /// `PipeWire` 1.0.5 answers `-J` with "invalid option".
    const USAGE_WITHOUT_JSON: &str = "pw-profiler [options]
  -h, --help                            Show this help
      --version                         Show version
  -r, --remote                          Remote daemon name
  -o, --output                          Profiler output name (default \"profiler.log\")
";

    #[test]
    fn the_json_option_is_looked_for_in_the_profilers_own_usage() {
        assert!(usage_offers_json(USAGE_WITH_JSON));
        assert!(!usage_offers_json(USAGE_WITHOUT_JSON));
        // A word that only contains the letters is not the option.
        assert!(!usage_offers_json(
            "  -o, --output   write --json-like text"
        ));
        assert!(!usage_offers_json(""));
    }

    #[test]
    fn the_version_is_the_library_the_tool_runs_with() {
        let printed =
            "pw-profiler\nCompiled with libpipewire 1.0.5\nLinked with libpipewire 1.0.5\n";
        assert_eq!(linked_version(printed).as_deref(), Some("1.0.5"));
        assert_eq!(linked_version("pw-profiler\n"), None);
    }

    #[test]
    fn a_profiler_without_the_option_is_not_available_and_names_its_version() {
        use super::super::{Fault, FaultKind};

        let lacking = ProgramFault::LacksOption {
            program: PROFILER_PROGRAM.to_owned(),
            option: PROFILER_JSON_OPTION.to_owned(),
            version: Some("1.0.5".to_owned()),
        };
        let fault = Fault::from(lacking);
        assert_eq!(fault.kind, FaultKind::NotAvailable);
        assert!(
            fault.message.contains("no `-J` option"),
            "{}",
            fault.message
        );
        assert!(fault.message.contains("version 1.0.5"), "{}", fault.message);

        let unversioned = Fault::from(ProgramFault::LacksOption {
            program: PROFILER_PROGRAM.to_owned(),
            option: PROFILER_JSON_OPTION.to_owned(),
            version: None,
        });
        assert_eq!(unversioned.kind, FaultKind::NotAvailable);
        assert!(unversioned.message.contains("did not report a version"));
    }

    #[test]
    fn a_dump_parses_to_its_objects() {
        let dump = parse_dump(DUMP).unwrap();
        assert_eq!(dump.objects.len(), 5);
        assert_eq!(dump.objects[0]["type"], "PipeWire:Interface:Core");
        // Valid output is read as printed, and nothing is reported.
        assert_eq!(dump.repair, None);
    }

    /// The shape `pw-dump` 1.4.9 printed: keyless values after `"Tag": [ ],`.
    const KEYLESS: &str = include_str!("../../tests/fixtures/pw-dump-keyless-members.json");

    #[test]
    fn keyless_values_in_an_object_are_skipped_and_the_rest_of_the_graph_is_kept() {
        // It is not JSON as printed.
        assert!(serde_json::from_str::<Value>(KEYLESS).is_err());

        let dump = parse_dump(KEYLESS).unwrap();
        let whole = parse_dump(DUMP).unwrap();
        assert_eq!(dump.objects.len(), whole.objects.len());
        // Every object but the damaged one is exactly what a clean dump gives.
        for (index, object) in dump.objects.iter().enumerate().filter(|(i, _)| *i != 2) {
            assert_eq!(*object, whole.objects[index]);
        }
        // The damaged one keeps everything that had a key, in its own order.
        let params = dump.objects[2]["info"]["params"].as_object().unwrap();
        assert_eq!(
            params.keys().collect::<Vec<_>>(),
            ["EnumFormat", "Tag"],
            "the member in front of the keyless values is kept"
        );
        assert_eq!(params["EnumFormat"][0]["format"], "BGRx");
        assert_eq!(params["Tag"], serde_json::json!([]));

        let repair = dump.repair.unwrap();
        assert!(repair.parse_error.contains("key must be a string"));
        assert!(
            repair.parse_error.contains("line 82"),
            "{}",
            repair.parse_error
        );
        assert_eq!(
            repair.skipped,
            [
                SkippedValue {
                    line: 82,
                    object_index: 2,
                    text: "[ ]".to_owned()
                },
                SkippedValue {
                    line: 83,
                    object_index: 2,
                    text: "[ ]".to_owned()
                },
            ]
        );
    }

    #[test]
    fn a_keyless_value_is_skipped_wherever_it_stands_in_its_object() {
        let read = |text: &str| parse_dump(text).unwrap();

        let first = read(r#"[{ [ 1, {"a": "]"} ], "id": 4 }]"#);
        assert_eq!(first.objects, [serde_json::json!({"id": 4})]);
        assert_eq!(
            first.repair.unwrap().skipped[0].text,
            r#"[ 1, {"a": "]"} ]"#
        );

        let middle = read(r#"[{ "id": 4, { "x": 1 }, 7, "name": "a, }" }]"#);
        assert_eq!(
            middle.objects,
            [serde_json::json!({"id": 4, "name": "a, }"})]
        );
        let skipped: Vec<String> = middle
            .repair
            .unwrap()
            .skipped
            .into_iter()
            .map(|s| s.text)
            .collect();
        assert_eq!(skipped, [r#"{ "x": 1 }"#, "7"]);

        // Each skipped value names the element of the array it was in.
        let second = read(r#"[{ "id": 1 }, { "id": 2, "p": { "k": [ ], null } }]"#);
        assert_eq!(second.objects[1]["p"], serde_json::json!({"k": []}));
        let repair = second.repair.unwrap();
        assert_eq!(repair.skipped[0].object_index, 1);
        assert_eq!(repair.skipped[0].text, "null");

        // Text that is not ASCII passes through untouched.
        let named = read("[{ \"name\": \"Écran\", [ ] }]");
        assert_eq!(named.objects[0]["name"], "Écran");
    }

    #[test]
    fn output_that_no_skipping_repairs_is_still_unparseable() {
        // Nothing keyless to skip: the first error is the answer.
        let fault = parse_dump("[{ \"id\": }]").unwrap_err();
        assert!(matches!(fault, ProgramFault::Unparseable { .. }));

        // Something was skipped and the rest is broken too.
        let fault = parse_dump("[{ \"id\": 1, [ ], \"x\": }]").unwrap_err();
        let ProgramFault::Unparseable { detail, .. } = &fault else {
            panic!("expected unparseable, got {fault:?}");
        };
        assert!(detail.contains("1 keyless values left out"), "{detail}");
    }

    #[test]
    fn output_that_is_not_json_is_unparseable_and_names_the_program() {
        let fault = parse_dump("Host is down").unwrap_err();
        let ProgramFault::Unparseable { program, .. } = &fault else {
            panic!("expected unparseable, got {fault:?}");
        };
        assert_eq!(program, "pw-dump");

        // A JSON document of the wrong shape is unreadable too.
        assert!(matches!(
            parse_dump("{\"id\": 0}"),
            Err(ProgramFault::Unparseable { .. })
        ));
    }

    #[test]
    fn objects_that_span_lines_are_cut_out_whole() {
        let mut splitter = ObjectSplitter::default();
        let mut objects = Vec::new();
        // Fed a line at a time with the line breaks put back, as the reader does.
        for line in PROFILER.lines() {
            objects.extend(splitter.push(line));
            objects.extend(splitter.push("\n"));
        }
        let parsed: Vec<Value> = objects
            .iter()
            .map(|text| parse_profiler_object(text).unwrap())
            .collect();

        let types: Vec<&str> = parsed.iter().filter_map(|o| o["type"].as_str()).collect();
        assert_eq!(
            types,
            [
                "info", "clock", "driver", "follower", "info", "clock", "driver", "follower"
            ]
        );
        assert_eq!(parsed[2]["signal"], 5_000_016_000_000_u64);
        // The last object in the fixture is cut off, as it is when the profiler
        // is stopped, and is not given back.
        assert_eq!(parsed.len(), 8);
    }

    #[test]
    fn braces_and_quotes_inside_strings_do_not_split_an_object() {
        let mut splitter = ObjectSplitter::default();
        let objects = splitter.push(r#"[{ "name": "a } \" { b", "id": 1 }, { "id": 2 }"#);
        assert_eq!(objects.len(), 2);
        assert_eq!(
            parse_profiler_object(&objects[0]).unwrap()["name"],
            "a } \" { b"
        );
    }

    #[test]
    fn an_object_split_across_pushes_is_joined() {
        let mut splitter = ObjectSplitter::default();
        assert_eq!(splitter.push("[{ \"type\": \"dri"), Vec::<String>::new());
        let objects = splitter.push("ver\", \"signal\": 7 },");
        assert_eq!(objects.len(), 1);
        assert_eq!(parse_profiler_object(&objects[0]).unwrap()["signal"], 7);
    }

    #[test]
    fn a_broken_object_is_unparseable_and_names_the_profiler() {
        let fault = parse_profiler_object("{ \"type\": driver }").unwrap_err();
        assert!(matches!(
            &fault,
            ProgramFault::Unparseable { program, .. } if program == "pw-profiler"
        ));
    }
}
