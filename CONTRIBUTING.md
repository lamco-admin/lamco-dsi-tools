# Contributing to lamco-dsi-tools

## Reporting a problem

Open an issue on <https://github.com/lamco-admin/lamco-dsi-tools/issues>. A report about a desktop is
most useful with a capture of that desktop, and one command takes it:

```bash
dsisee check --out capture.json                   # reads and records; changes nothing, shows no dialog
dsitell bundle capture.json --out bundle.json     # a redacted copy
```

Attach `bundle.json`, not `capture.json`. The capture holds your login name, your host name and
other details of the machine, and the bundle replaces the kinds of value listed in
[SECURITY.md](SECURITY.md). The redaction is a best effort, so read the bundle before you attach it.

Say also which desktop and which version of it, which version of the toolkit (`dsisee --version`),
whether it is a release tarball or your own build and with which features, and the command that went
wrong with what it printed. If the problem is with a command other than `check`, the capture that
command wrote with `--out`, bundled the same way, is what shows it.

A vulnerability is not reported in an issue. See [SECURITY.md](SECURITY.md).

An issue stays open until a release holds the fix, not until the fix is written.

## How this repository works

Development happens in a private tree. This public repository is a mirror of it: It gets one commit
for each release, and its files are written by the release process and never edited here.

So a pull request is not merged with the button. It is read as a patch. One that is taken is applied
in the development tree, sometimes reworked or extended to the other places the same problem shows,
and it reaches this repository with the next release. Its author is credited by name in that
release's commit and in its release notes. The pull request is closed when that release is out, with
a note that names it.

A small, focused patch with the reason for it is the easiest to take. For anything larger, open an
issue first and say what you have in mind.

## Building

Rust 1.89 or later builds it. CI lints with Rust 1.100.0, and an older clippy raises and misses other
lints, so run the clippy checks below as `cargo +1.100.0 clippy ...` where you have that toolchain. The
repository is a Cargo workspace of two packages: `lamco-dsi-tools`, and the
helper crate `crates/lamco-dmabuf-read`. A cargo command run at the top with no `-p` and no
`--workspace` builds the first alone.

```bash
cargo build --release                        # the default features
cargo build --release --features portable    # everything that links no system library
cargo build --release --features full        # and the PipeWire client
```

`--features full` links libpipewire-0.3 and needs its development files (1.4.2 is the release it is built
against, and 0.3.65 is too old; `libpipewire-0.3-dev` on Debian), `pkg-config` and libclang. Every other feature set needs nothing
but Rust. The README's "Building" section has the table of features.

## The checks a change has to pass

These are the checks the CI workflow runs (`.github/workflows/ci.yml`). Run them before sending a
patch, one at a time:

```bash
cargo fmt --all --check

# Every feature set builds.
cargo build --locked
cargo build --locked --no-default-features
cargo build --locked --features portable
for feature in eis capture input kernel clipboard outputs; do
    cargo build --locked --no-default-features --features "$feature"
done

# The static build. CI builds it for aarch64-unknown-linux-musl too.
cargo build --locked --release --features portable --target x86_64-unknown-linux-musl

# Tests and lints, with the portable set and with no feature.
cargo test --locked --features portable
cargo test --locked --no-default-features
cargo clippy --locked --features portable --all-targets -- -D warnings
cargo clippy --locked --no-default-features --all-targets -- -D warnings

# The helper crate.
cargo build --locked -p lamco-dmabuf-read
cargo test --locked -p lamco-dmabuf-read -- --nocapture
cargo clippy --locked -p lamco-dmabuf-read --all-targets -- -D warnings

# With libpipewire's development files installed.
cargo build --locked --features full --workspace
cargo test --locked --features full --workspace
cargo clippy --locked --features full --workspace --all-targets -- -D warnings
```

Clippy's pedantic group is denied, and a newer clippy raises lints an older one does not. CI lints
with the Rust version named at the top of its workflow file, so that is the version to match.

The helper crate's test of a real DMA-BUF needs `/dev/udmabuf`. Where it cannot be opened the test
prints `NOT RUN` and passes, which is why its tests are run with `--nocapture`: Read the line.

The tests need no desktop. What is tested is the pure half of a dissector, a lens or a driver, from
records and fixtures, and the three programs' help and their reading of stored captures. A test you
add should need no desktop either.

## What the code holds itself to

- `unsafe` is forbidden in the main package. The helper crate is the one place that has it, and
  every block there states its `// SAFETY:` argument.
- No `#[allow(...)]`. Use `#[expect(..., reason = "...")]`, and check it in every feature set,
  because an expectation that is not met is an error.
- A command that changes the machine goes in `dsido` and never in `dsisee`. Nothing `dsitell` is
  built from may reach the system. Tests hold both.
- A dissector records what a protocol said in the protocol's own terms and never interprets. A fact
  that could not be read is recorded as not read, with the reason. An interpretation lives in
  `src/lens/` and reads records.
- The README and the built-in help describe what the code does. A change to a command changes both
  in the same patch. The stored help under `tests/fixtures/help/` is written again with
  `DSI_WRITE_HELP=1 cargo test --locked --features portable --test help_output`. The man pages
  under `doc/man/` and the shell completions under `completions/` are generated from the same
  command definitions and held to them by a test. They are written again with
  `DSI_WRITE_MANUAL=1 cargo test --locked --features portable manual`, also after the version
  changes, since each page carries it.
- The whole-capture fixtures under `tests/fixtures/captures/` are written by
  `scripts/make-capture-fixtures.py` and are not edited by hand. Nothing that names a real machine
  or a real login goes into a fixture.
- `docs/reference/findings.md` is generated: After a change to the catalog, run
  `dsitell findings --markdown > docs/reference/findings.md`. A finding's identifier never changes
  meaning once released.
- The capture format is described in `docs/reference/capture-format.md`. Change the two together.
- Comments say why, not what.

Commit messages follow the conventional form (`feat:`, `fix:`, `refactor:`, `docs:`, `test:`,
`chore:`), with the reason in the body.

## Running the tools while you work

`dsisee` without `--allow-dialogs` reads and records and is safe to run anywhere. A `dsido` command
changes the machine it runs on: It injects input into the live desktop, replaces the clipboard,
changes an output or makes a sound, and `dsido kernel inject` reaches every program that reads input
devices, whatever session it was started from. Run them on a machine nobody else is using.

## License

The toolkit is licensed under either of the Apache License, Version 2.0 or the MIT license, at your
option. Unless you state otherwise, a contribution you submit for inclusion in it is licensed the
same way, with no additional terms.
