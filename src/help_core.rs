//! Built-in command documentation: The part every program of a toolkit
//! shares, and that a second toolkit takes whole.
//!
//! Each program keeps its own registry of [`CommandDoc`] entries, and the
//! toolkit says what its categories are through [`HelpCategory`]. The
//! formatters here give every program the same three help surfaces: The
//! command table under `--help`, the grouped listing under `help`, and one
//! command in full under `help <cmd>`.
//!
//! This file is mirrored into another repository, which copies it whole and
//! never edits it (`docs/reference/mirrored-sources.md`). It names no module
//! of this crate, no build feature and no subject a toolkit is about: What a
//! category is called and where it stands in a listing come from the toolkit.

use std::fmt::Write;

use anyhow::{Result, bail};

/// What a toolkit groups its commands by. The toolkit's own type says what
/// each category is called and in which order the listings show them; a
/// category no command of a registry is in is left out of that program's
/// listings, so one order serves every program of the toolkit.
pub(crate) trait HelpCategory: Copy + PartialEq + 'static {
    /// Every category, in the order the listings group by.
    const ORDER: &'static [Self];

    /// The heading a listing gives the category.
    fn label(self) -> &'static str;
}

/// How settled a command is. A toolkit that does not grade its commands
/// leaves the field of [`CommandDoc`] empty, and nothing is printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Maturity {
    Stable,
    Beta,
    Experimental,
}

impl Maturity {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
            Self::Experimental => "experimental",
        }
    }
}

pub(crate) struct CommandDoc<C> {
    /// The command as typed after the program name, its group first when it
    /// has one.
    pub name: &'static str,
    /// Other names the parser accepts for the same command.
    pub aliases: &'static [&'static str],
    /// Category for grouping in the listings.
    pub category: C,
    /// One line, shown in the compact table.
    pub summary: &'static str,
    /// The full syntax line.
    pub syntax: &'static str,
    /// Arguments and options, each with its description.
    pub args: &'static [(&'static str, &'static str)],
    /// Practical examples, one per entry.
    pub examples: &'static [&'static str],
    /// What the command needs from the machine: Sockets, files, other
    /// programs, a build feature.
    pub needs: &'static str,
    /// The command asks for permission, so a person has to answer a dialog
    /// before it can continue.
    pub permission_dialog: bool,
    /// The command needs more privilege than the logged-in user has.
    pub needs_privilege: bool,
    /// The command changes something on the machine beyond reading from it.
    pub side_effects: bool,
    /// What the command does, step by step, and what it doesn't do.
    pub notes: &'static str,
    /// Where the command stands in the toolkit's own scale of how far a
    /// command reaches, in the toolkit's words. `None` in a toolkit with no
    /// such scale, and then nothing is printed.
    pub layer: Option<&'static str>,
    /// How settled the command is. `None` prints nothing.
    pub maturity: Option<Maturity>,
}

impl<C> CommandDoc<C> {
    /// Short tags for the listings, so a gated command is visible before it is
    /// run and not only in its detailed help.
    fn gate_tags(&self) -> String {
        let mut tags = String::new();
        if self.permission_dialog {
            tags.push_str(" [dialog]");
        }
        if self.needs_privilege {
            tags.push_str(" [privileged]");
        }
        if self.side_effects {
            tags.push_str(" [side effects]");
        }
        tags
    }
}

/// Grouped, compact command table (category label, then name and summary),
/// used in each tool's `--help` after-help.
pub(crate) fn command_table<C: HelpCategory>(cmds: &[CommandDoc<C>]) -> String {
    let mut out = String::with_capacity(2048);
    for &cat in C::ORDER {
        let in_cat: Vec<&CommandDoc<C>> = cmds.iter().filter(|c| c.category == cat).collect();
        if in_cat.is_empty() {
            continue;
        }
        let _ = writeln!(out, "  {}", cat.label());
        for cmd in in_cat {
            let name_col = if cmd.aliases.is_empty() {
                cmd.name.to_owned()
            } else {
                format!("{} ({})", cmd.name, cmd.aliases.join(", "))
            };
            let _ = writeln!(out, "    {name_col:<20} {}{}", cmd.summary, cmd.gate_tags());
        }
        out.push('\n');
    }
    out
}

/// Grouped, detailed command listing (name, gates, summary, syntax), used by
/// each tool's `<bin> help`.
pub(crate) fn command_listing<C: HelpCategory>(cmds: &[CommandDoc<C>]) -> String {
    let mut out = String::with_capacity(4096);
    for &cat in C::ORDER {
        let in_cat: Vec<&CommandDoc<C>> = cmds.iter().filter(|c| c.category == cat).collect();
        if in_cat.is_empty() {
            continue;
        }
        let _ = writeln!(out, "{}:", cat.label());
        for cmd in in_cat {
            write_listing_entry(&mut out, cmd);
        }
    }
    out
}

/// The listing for the commands that share a first word (`<bin> help
/// <group>`), or nothing when no command starts with it.
pub(crate) fn group_listing<C>(cmds: &[CommandDoc<C>], group: &str) -> Option<String> {
    let members: Vec<&CommandDoc<C>> = cmds
        .iter()
        .filter(|c| c.name.split(' ').next() == Some(group) && c.name != group)
        .collect();
    if members.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(1024);
    for cmd in members {
        write_listing_entry(&mut out, cmd);
    }
    Some(out)
}

fn write_listing_entry<C>(out: &mut String, cmd: &CommandDoc<C>) {
    let aliases = if cmd.aliases.is_empty() {
        String::new()
    } else {
        format!(" (aliases: {})", cmd.aliases.join(", "))
    };
    let _ = writeln!(out, "  {}{aliases}{}", cmd.name, cmd.gate_tags());
    let _ = writeln!(out, "    {}", cmd.summary);
    let _ = writeln!(out, "    Syntax: {}", cmd.syntax);
    if let Some(layer) = cmd.layer {
        let _ = writeln!(out, "    Layer: {layer}");
    }
    if let Some(maturity) = cmd.maturity {
        let _ = writeln!(out, "    Maturity: {}", maturity.label());
    }
    out.push('\n');
}

/// Detailed help for a single command.
pub(crate) fn command_help<C>(bin: &str, cmds: &[CommandDoc<C>], name: &str) -> Option<String> {
    let cmd = cmds
        .iter()
        .find(|c| c.name == name || c.aliases.contains(&name))?;

    let mut out = String::with_capacity(2048);
    let _ = writeln!(out, "{bin} {}", cmd.name);
    if !cmd.aliases.is_empty() {
        let _ = writeln!(out, "Aliases: {}", cmd.aliases.join(", "));
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "  {}", cmd.summary);
    let _ = writeln!(out);
    let _ = writeln!(out, "SYNTAX:");
    let _ = writeln!(out, "  {bin} {}", cmd.syntax);
    let _ = writeln!(out);

    if !cmd.args.is_empty() {
        let _ = writeln!(out, "ARGUMENTS:");
        let max_name = cmd.args.iter().map(|(n, _)| n.len()).max().unwrap_or(0);
        for (arg_name, desc) in cmd.args {
            write_argument(&mut out, arg_name, max_name, desc);
        }
        let _ = writeln!(out);
    }

    let _ = writeln!(out, "EXAMPLES:");
    for ex in cmd.examples {
        let _ = writeln!(out, "  {ex}");
    }
    let _ = writeln!(out);

    if !cmd.notes.is_empty() {
        let _ = writeln!(out, "NOTES:");
        write_wrapped(&mut out, cmd.notes);
        let _ = writeln!(out);
    }

    let _ = writeln!(out, "NEEDS:");
    write_wrapped(&mut out, cmd.needs);
    let _ = writeln!(out);

    let _ = writeln!(out, "GATES:");
    let _ = writeln!(
        out,
        "  Permission dialog:  {}",
        gate_label(
            cmd.permission_dialog,
            "yes, a person has to approve it on the desktop",
        )
    );
    let _ = writeln!(
        out,
        "  Privilege:          {}",
        gate_label(cmd.needs_privilege, "yes, more than the logged-in user has")
    );
    let _ = writeln!(
        out,
        "  Side effects:       {}",
        gate_label(cmd.side_effects, "yes, it changes the machine's state")
    );

    if let Some(layer) = cmd.layer {
        let _ = writeln!(out);
        let _ = writeln!(out, "LAYER:");
        write_wrapped(&mut out, layer);
    }
    if let Some(maturity) = cmd.maturity {
        let _ = writeln!(out);
        let _ = writeln!(out, "MATURITY:");
        let _ = writeln!(out, "  {}", maturity.label());
    }

    Some(out)
}

fn gate_label(applies: bool, when_it_does: &'static str) -> &'static str {
    if applies { when_it_does } else { "no" }
}

const WRAP_COLUMN: usize = 78;

/// Word-wrap at 78 columns with a two-space indent.
fn write_wrapped(out: &mut String, text: &str) {
    write_wrapped_after(out, "  ", "  ", text);
}

/// One argument: Its name in a column, its description wrapped beside it.
fn write_argument(out: &mut String, name: &str, name_width: usize, description: &str) {
    let first = format!("  {name:<name_width$}  ");
    let rest = " ".repeat(first.len());
    write_wrapped_after(out, &first, &rest, description);
}

/// Word-wrap `text`, starting the first line with `first` and the others with
/// `rest`. A word longer than the room left is put on a line of its own.
fn write_wrapped_after(out: &mut String, first: &str, rest: &str, text: &str) {
    let mut line = String::from(first);
    let mut prefix_len = first.len();
    for word in text.split_whitespace() {
        if line.len() + word.len() + 1 > WRAP_COLUMN && line.len() > prefix_len {
            let _ = writeln!(out, "{}", line.trim_end());
            line = String::from(rest);
            prefix_len = rest.len();
        }
        if line.len() > prefix_len {
            line.push(' ');
        }
        line.push_str(word);
    }
    if line.len() > prefix_len {
        let _ = writeln!(out, "{}", line.trim_end());
    }
}

/// Every command name and alias, sorted, for the "unknown command" message.
pub(crate) fn all_command_names<C>(cmds: &[CommandDoc<C>]) -> Vec<&'static str> {
    let mut names: Vec<&str> = cmds
        .iter()
        .flat_map(|c| std::iter::once(c.name).chain(c.aliases.iter().copied()))
        .collect();
    names.sort_unstable();
    names
}

/// One program's help data: Its name, its registry, and the text of `<bin> help`.
pub(crate) struct HelpPages<C: 'static> {
    pub bin: &'static str,
    pub commands: &'static [CommandDoc<C>],
    pub full_help: fn() -> String,
}

/// `<bin> help [command]`: The full listing, one command, or one group.
pub(crate) fn print_help<C>(pages: &HelpPages<C>, topic: &[String]) -> Result<()> {
    if topic.is_empty() {
        print!("{}", (pages.full_help)());
        return Ok(());
    }

    let name = topic.join(" ");
    if let Some(text) = command_help(pages.bin, pages.commands, &name) {
        print!("{text}");
        return Ok(());
    }
    if let Some(text) = group_listing(pages.commands, &name) {
        println!("{} {name} commands:\n", pages.bin);
        print!("{text}");
        println!(
            "Run `{} help {name} <command>` for one command in full.",
            pages.bin
        );
        return Ok(());
    }

    eprintln!("unknown command '{name}'");
    eprintln!(
        "available commands: {}",
        all_command_names(pages.commands).join(", ")
    );
    bail!("no help for '{name}'");
}

/// The commands the argument parser accepts, as the registry would name them.
/// A tool's tests compare this with its registry, so a command can't be added
/// to one and forgotten in the other.
#[cfg(test)]
pub(crate) fn parser_command_names(parser: &clap::Command) -> Vec<String> {
    fn collect(cmd: &clap::Command, prefix: &str, out: &mut Vec<String>) {
        for sub in cmd.get_subcommands() {
            let path = if prefix.is_empty() {
                sub.get_name().to_owned()
            } else {
                format!("{prefix} {}", sub.get_name())
            };
            if sub.get_subcommands().next().is_none() {
                out.push(path);
            } else {
                collect(sub, &path, out);
            }
        }
    }
    let mut names = Vec::new();
    collect(parser, "", &mut names);
    names.sort_unstable();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Shelf {
        Reading,
        Writing,
        Unused,
    }

    impl HelpCategory for Shelf {
        const ORDER: &'static [Self] = &[Self::Reading, Self::Writing, Self::Unused];

        fn label(self) -> &'static str {
            match self {
                Self::Reading => "Reading (files, sockets)",
                Self::Writing => "Writing",
                Self::Unused => "Unused",
            }
        }
    }

    // The registry lists the writing command first, so that a listing in
    // the order of the categories is told from one in the order written.
    static SAMPLE: &[CommandDoc<Shelf>] = &[
        CommandDoc {
            name: "disk write",
            aliases: &["dw"],
            category: Shelf::Writing,
            summary: "Write a block",
            syntax: "disk write [--pattern <name>]",
            args: &[("--pattern <name>", "What to write.")],
            examples: &["tool disk write"],
            needs: "A disk.",
            permission_dialog: true,
            needs_privilege: false,
            side_effects: true,
            notes: "",
            layer: Some("4, changes what it is pointed at"),
            maturity: Some(Maturity::Beta),
        },
        CommandDoc {
            name: "file read",
            aliases: &[],
            category: Shelf::Reading,
            summary: "Report a file",
            syntax: "file read",
            args: &[],
            examples: &["tool file read"],
            needs: "The file.",
            permission_dialog: false,
            needs_privilege: false,
            side_effects: false,
            notes: "Reads and reports.",
            layer: None,
            maturity: None,
        },
    ];

    #[test]
    fn the_table_groups_in_the_order_of_the_categories_and_tags_gated_commands() {
        let table = command_table(SAMPLE);
        let reading = table.find("Reading (files, sockets)").unwrap();
        let writing = table.find("  Writing\n").unwrap();
        assert!(reading < writing);
        assert!(table.contains("Write a block [dialog] [side effects]"));
        assert!(table.contains("disk write (dw)"));
        assert!(!table.contains("Unused"));

        let listing = command_listing(SAMPLE);
        assert!(
            listing.find("Reading (files, sockets):").unwrap() < listing.find("Writing:").unwrap()
        );
        assert!(!listing.contains("Unused"));
    }

    #[test]
    fn detailed_help_states_all_three_gates() {
        let read_only = command_help("tool", SAMPLE, "file read").unwrap();
        assert!(read_only.contains("Permission dialog:  no"));
        assert!(read_only.contains("Privilege:          no"));
        assert!(read_only.contains("Side effects:       no"));

        let gated = command_help("tool", SAMPLE, "disk write").unwrap();
        assert!(gated.contains("Permission dialog:  yes"));
        assert!(gated.contains("Privilege:          no"));
        assert!(gated.contains("Side effects:       yes"));
        assert!(gated.contains("tool disk write [--pattern <name>]"));
        assert_eq!(command_help("tool", SAMPLE, "dw").unwrap(), gated);
    }

    #[test]
    fn layer_and_maturity_print_where_they_are_set_and_nowhere_else() {
        let set = command_help("tool", SAMPLE, "disk write").unwrap();
        assert!(set.ends_with(
            "  Side effects:       yes, it changes the machine's state\n\
             \nLAYER:\n  4, changes what it is pointed at\n\
             \nMATURITY:\n  beta\n"
        ));
        let unset = command_help("tool", SAMPLE, "file read").unwrap();
        assert!(unset.ends_with("  Side effects:       no\n"));
        assert!(!unset.contains("LAYER") && !unset.contains("MATURITY"));

        let listing = command_listing(SAMPLE);
        assert!(listing.contains(
            "    Syntax: disk write [--pattern <name>]\n    Layer: 4, changes what it is pointed \
             at\n    Maturity: beta\n\n"
        ));
        assert!(listing.contains("    Syntax: file read\n\n"));
        assert_eq!(listing.matches("Layer:").count(), 1);
        assert_eq!(listing.matches("Maturity:").count(), 1);

        let group = group_listing(SAMPLE, "disk").unwrap();
        assert!(group.contains("    Maturity: beta\n"));
        assert!(!group_listing(SAMPLE, "file").unwrap().contains("Layer"));

        for (maturity, label) in [
            (Maturity::Stable, "stable"),
            (Maturity::Beta, "beta"),
            (Maturity::Experimental, "experimental"),
        ] {
            assert_eq!(maturity.label(), label);
        }
    }

    #[test]
    fn a_miss_returns_nothing_and_the_names_are_sorted() {
        assert!(command_help("tool", SAMPLE, "nosuch").is_none());
        assert_eq!(
            all_command_names(SAMPLE),
            vec!["disk write", "dw", "file read"]
        );
    }

    #[test]
    fn a_group_lists_its_members_only() {
        let group = group_listing(SAMPLE, "file").unwrap();
        assert!(group.contains("file read"));
        assert!(!group.contains("disk write"));
        assert!(group_listing(SAMPLE, "nosuch").is_none());
    }

    #[test]
    fn a_long_argument_description_wraps_under_itself() {
        let mut out = String::new();
        write_argument(&mut out, "--flag <x>", 12, &"word ".repeat(40));
        let lines: Vec<&str> = out.lines().collect();
        assert!(lines.len() > 1);
        assert!(lines[0].starts_with("  --flag <x>    word"));
        assert!(lines[1].starts_with("                word"));
        assert!(lines.iter().all(|l| l.len() <= 78));
    }

    #[test]
    fn long_notes_wrap_inside_78_columns() {
        let mut out = String::new();
        write_wrapped(&mut out, &"word ".repeat(60));
        assert!(out.lines().count() > 1);
        assert!(out.lines().all(|l| l.len() <= 78 && l.starts_with("  ")));
    }
}
