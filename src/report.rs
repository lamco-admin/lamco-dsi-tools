//! The output forms every command shares: versioned JSON and `JUnit` XML.

use std::fmt::Write;
use std::time::Duration;

use anyhow::Result;
use serde::Serialize;

/// Format version of a command's JSON report. Each command has its own report
/// shape; the version changes when a field of any of them is renamed, removed
/// or changes meaning. Added fields don't change it.
pub(crate) const REPORT_SCHEMA_VERSION: &str = "v1";

/// A report with its format version in front of its own fields.
#[derive(Serialize)]
struct Versioned<'a, T: Serialize> {
    schema_version: &'static str,
    #[serde(flatten)]
    report: &'a T,
}

/// Print a command's report as JSON, with `schema_version` as its first field.
pub(crate) fn print_json<T: Serialize>(report: &T) -> Result<()> {
    println!("{}", versioned_json(report)?);
    Ok(())
}

pub(crate) fn versioned_json<T: Serialize>(report: &T) -> Result<String> {
    Ok(serde_json::to_string_pretty(&Versioned {
        schema_version: REPORT_SCHEMA_VERSION,
        report,
    })?)
}

/// A single test case result from a probe subcommand.
pub(crate) struct JunitTestCase {
    pub name: String,
    pub duration: Duration,
    pub failure: Option<String>,
    /// Why the case was not judged. A skipped case is neither a pass nor a
    /// failure, and a reader of the report sees it as such.
    pub skipped: Option<String>,
}

/// Accumulates test cases and writes `JUnit` XML.
pub(crate) struct JunitReport {
    pub suite_name: String,
    pub cases: Vec<JunitTestCase>,
}

impl JunitReport {
    pub(crate) fn new(suite_name: &str) -> Self {
        Self {
            suite_name: suite_name.to_owned(),
            cases: Vec::new(),
        }
    }

    pub(crate) fn add(&mut self, name: &str, duration: Duration, failure: Option<String>) {
        self.cases.push(JunitTestCase {
            name: name.to_owned(),
            duration,
            failure,
            skipped: None,
        });
    }

    /// Add a case that was not judged, with the reason.
    pub(crate) fn add_skipped(&mut self, name: &str, reason: String) {
        self.cases.push(JunitTestCase {
            name: name.to_owned(),
            duration: Duration::ZERO,
            failure: None,
            skipped: Some(reason),
        });
    }

    pub(crate) fn to_xml(&self) -> String {
        let total_time: f64 = self.cases.iter().map(|c| c.duration.as_secs_f64()).sum();
        let failures = self.cases.iter().filter(|c| c.failure.is_some()).count();
        let skipped = self.cases.iter().filter(|c| c.skipped.is_some()).count();

        let mut xml = String::with_capacity(4096);
        xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        let _ = writeln!(
            xml,
            "<testsuites tests=\"{}\" failures=\"{failures}\" skipped=\"{skipped}\" time=\"{total_time:.3}\">",
            self.cases.len()
        );
        let _ = writeln!(
            xml,
            "  <testsuite name=\"{}\" tests=\"{}\" failures=\"{failures}\" skipped=\"{skipped}\" time=\"{total_time:.3}\">",
            xml_escape(&self.suite_name),
            self.cases.len()
        );

        for case in &self.cases {
            let secs = case.duration.as_secs_f64();
            let verdict = match (&case.failure, &case.skipped) {
                (Some(message), _) => Some(("failure", message)),
                (None, Some(reason)) => Some(("skipped", reason)),
                (None, None) => None,
            };
            if let Some((element, message)) = verdict {
                let _ = writeln!(
                    xml,
                    "    <testcase name=\"{}\" time=\"{secs:.3}\">",
                    xml_escape(&case.name)
                );
                let _ = writeln!(
                    xml,
                    "      <{element} message=\"{}\"/>",
                    xml_escape(message)
                );
                xml.push_str("    </testcase>\n");
            } else {
                let _ = writeln!(
                    xml,
                    "    <testcase name=\"{}\" time=\"{secs:.3}\"/>",
                    xml_escape(&case.name)
                );
            }
        }

        xml.push_str("  </testsuite>\n");
        xml.push_str("</testsuites>\n");
        xml
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize)]
    struct Sample {
        name: &'static str,
        size: (u32, u32),
    }

    #[test]
    fn a_report_gains_its_schema_version_and_keeps_its_fields() {
        let text = versioned_json(&Sample {
            name: "x",
            size: (3, 4),
        })
        .unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["schema_version"], "v1");
        assert_eq!(json["name"], "x");
        assert_eq!(json["size"][1], 4);
        // The version comes first, so a reader that scans the head of a large
        // report finds it without parsing the whole document.
        assert!(
            text.trim_start_matches(['{', '\n', ' '])
                .starts_with("\"schema_version\"")
        );
    }

    #[test]
    fn junit_counts_failures_and_escapes_text() {
        let mut report = JunitReport::new("dsisee");
        report.add("portal-diagnose", Duration::from_millis(1500), None);
        report.add(
            "observe",
            Duration::from_millis(500),
            Some("a < b & \"c\"".to_owned()),
        );
        let xml = report.to_xml();
        assert!(
            xml.contains("<testsuites tests=\"2\" failures=\"1\" skipped=\"0\" time=\"2.000\">")
        );
        assert!(xml.contains("<testsuite name=\"dsisee\""));
        assert!(xml.contains("message=\"a &lt; b &amp; &quot;c&quot;\""));
    }

    #[test]
    fn a_skipped_case_is_neither_a_pass_nor_a_failure() {
        let mut report = JunitReport::new("dsitell health");
        report.add("session", Duration::ZERO, None);
        report.add_skipped("clipboard", "not examined: no dissector".to_owned());
        let xml = report.to_xml();
        assert!(xml.contains("tests=\"2\" failures=\"0\" skipped=\"1\""));
        assert!(xml.contains("<skipped message=\"not examined: no dissector\"/>"));
        assert!(xml.contains("<testcase name=\"session\" time=\"0.000\"/>"));
    }
}
