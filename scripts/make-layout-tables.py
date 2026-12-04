#!/usr/bin/env python3
"""Generate src/drive/layout_tables.rs: Which key, at which level, types a
character on a keyboard layout.

Nothing in the tables is written from memory. A keymap is given to `xkbcomp`
by the include names a compositor is given (`pc+<layout>+inet(evdev)`), which
compiles it from the xkeyboard-config symbols files into every key with its
type and the keysym at each level, without a display. A keysym is given its
character by the comment `keysymdef.h` of xorgproto has beside its
definition (`/* U+00DF LATIN SMALL LETTER SHARP S */`), or by its own name
where that is `U` and a code point.

Usage: scripts/make-layout-tables.py [--keysymdef PATH] [--xkb DIR]
It writes the Rust file in place. Run `cargo fmt --all` after it.
"""

import argparse
import datetime
import hashlib
import pathlib
import re
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "src" / "drive" / "layout_tables.rs"

# The layouts a table is made for: The name `--layout` takes, and the symbols
# it stands for.
LAYOUTS = ["us", "gb", "de", "fr"]

# The keys of the alphanumeric block, by the names xkeyboard-config gives the
# places on a keyboard. The keypad is left out: What it types depends on Num
# Lock, which no route here sets.
PLACES = (["TLDE"] + [f"AE{n:02}" for n in range(1, 13)]
          + [f"AD{n:02}" for n in range(1, 13)] + [f"AC{n:02}" for n in range(1, 12)]
          + ["BKSL", "LSGT"] + [f"AB{n:02}" for n in range(1, 11)] + ["SPCE"])

# The key types whose levels are reached the one way a route here reaches
# them: Level 1 with nothing held, 2 with Shift, 3 with the third-level
# chooser, 4 with both. A key of another type is left out.
LEVEL_TYPES = {"ONE_LEVEL": 1, "TWO_LEVEL": 2, "ALPHABETIC": 2, "FOUR_LEVEL": 4,
               "FOUR_LEVEL_ALPHABETIC": 4, "FOUR_LEVEL_SEMIALPHABETIC": 4,
               # Its fifth level is reached with Caps Lock, which no route here sets,
               # and its first four as those of the others.
               "FOUR_LEVEL_PLUS_LOCK": 4}

# The key beside the left Shift, which a keyboard of 105 keys has and one of
# 104 does not. A character another key types too is listed on that other key.
EXTRA_KEY = 86

# The key that chooses the third level where a layout has one, and the evdev
# code of the right Alt key it is on.
LEVEL3_KEYSYM = "ISO_Level3_Shift"
RIGHT_ALT = 100

KEYMAP = """xkb_keymap {{
\txkb_keycodes {{ include "evdev+aliases(qwerty)" }};
\txkb_types {{ include "complete" }};
\txkb_compat {{ include "complete" }};
\txkb_symbols {{ include "{symbols}" }};
\txkb_geometry {{ include "pc(pc105)" }};
}};
"""


def symbols_of(layout):
    """The symbols a layout's name stands for, as a compositor is given them."""
    return f"pc+{layout}+inet(evdev)"


def keysym_characters(path):
    """Each keysym name with the character the header's comment gives it. A
    comment in parentheses marks a keysym as deprecated or as only like the
    character, and is not taken."""
    found = {}
    pattern = re.compile(r"#define XK_(\w+)\s+0x[0-9a-fA-F]+\s*/\*\s*U\+([0-9A-Fa-f]{4,6})\s")
    for line in path.read_text().splitlines():
        match = pattern.match(line)
        if match:
            found.setdefault(match.group(1), chr(int(match.group(2), 16)))
    return found


def character_of(keysym, named):
    if keysym in named:
        return named[keysym]
    if re.fullmatch(r"U[0-9A-Fa-f]{4,6}", keysym):
        return chr(int(keysym[1:], 16))
    return None


def compiled(layout, xkb):
    with tempfile.TemporaryDirectory(dir="/var/tmp") as work:
        source = pathlib.Path(work) / "keymap.xkb"
        target = pathlib.Path(work) / "keymap.out"
        source.write_text(KEYMAP.format(symbols=symbols_of(layout)))
        subprocess.run(["xkbcomp", "-xkb", f"-I{xkb}", str(source), str(target)], check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return target.read_text()


def keys_of(text):
    """Each key of a compiled keymap: Its evdev code, its type and its keysyms
    by level. The X key code of the keymap is the evdev code plus 8."""
    codes = {name: int(code) - 8
             for name, code in re.findall(r"^\s*<(\w+)>\s*=\s*(\d+);", text, re.M)}
    symbols = text[text.index("xkb_symbols"):]
    keys = {}
    typed = re.compile(r'key\s*<(\w+)>\s*\{\s*type=\s*"([^"]+)",\s*symbols\[Group1\]=\s*\[([^\]]*)\]')
    short = re.compile(r"key\s*<(\w+)>\s*\{\s*\[([^\]]*)\]\s*\};")
    for name, kind, listed in typed.findall(symbols):
        keys[name] = (codes[name], kind, [s.strip() for s in listed.split(",")])
    for name, listed in short.findall(symbols):
        syms = [s.strip() for s in listed.split(",")]
        keys.setdefault(name, (codes[name], "TWO_LEVEL" if len(syms) > 1 else "ONE_LEVEL", syms))
    return keys


def preference(level, code):
    """Which of two keys that type one character is listed: A key every
    keyboard has before the extra one, then the lower level, then the lower
    code."""
    return (code == EXTRA_KEY, level, code)


def table_of(layout, named, xkb):
    keys = keys_of(compiled(layout, xkb))
    has_level3 = LEVEL3_KEYSYM in keys.get("RALT", (0, "", []))[2] and keys["RALT"][0] == RIGHT_ALT
    typed, dead = {}, {}
    for place in PLACES:
        if place not in keys:
            continue
        code, kind, syms = keys[place]
        levels = min(LEVEL_TYPES.get(kind, 0), len(syms), 4 if has_level3 else 2)
        for level in range(levels):
            keysym = syms[level]
            if keysym.startswith("dead_"):
                dead.setdefault(keysym, (level, code))
                continue
            character = character_of(keysym, named)
            if character is None or keysym in ("NoSymbol", "VoidSymbol"):
                continue
            if character not in typed or preference(level, code) < preference(*typed[character]):
                typed[character] = (level, code)
    return typed, dead, has_level3


# The character a dead key would give by itself if it were no dead key: What
# a person means who asks for that character. Only these are named as dead
# in a refusal; a layout's other dead keys change nothing about a character
# the layout does not have.
SPACING = {"dead_grave": "`", "dead_acute": "´", "dead_circumflex": "^",
           "dead_tilde": "~", "dead_diaeresis": "¨", "dead_cedilla": "¸"}


def rust_char(character):
    if character == "'":
        return "'\\''"
    if character == "\\":
        return "'\\\\'"
    if character.isascii() and character.isprintable():
        return f"'{character}'"
    return f"'\\u{{{ord(character):x}}}'"


def version_of(package):
    return subprocess.run(["dpkg-query", "-W", "-f=${Version}", package], check=True,
                          capture_output=True, text=True).stdout.strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--keysymdef", default="/var/tmp/dsi-build/xkb-src/keysymdef.h")
    parser.add_argument("--xkb", default="/usr/share/X11/xkb")
    parser.add_argument("--keysymdef-tag", default="xorgproto-2024.1")
    args = parser.parse_args()

    header = pathlib.Path(args.keysymdef)
    named = keysym_characters(header)
    fetched = datetime.date.fromtimestamp(header.stat().st_mtime).isoformat()
    digest = hashlib.sha256(header.read_bytes()).hexdigest()
    xkbcomp = subprocess.run(["xkbcomp", "-version"], capture_output=True, text=True)
    xkbcomp_version = (xkbcomp.stdout + xkbcomp.stderr).split()[1]

    out = [
        "//! Which key types a character on a keyboard layout, and at which level.",
        "//!",
        "//! Generated by `scripts/make-layout-tables.py`. Do not edit: Run the script",
        "//! again. Nothing here is written from memory.",
        "//!",
        "//! Where each table comes from:",
        "//!",
        f"//! - The symbols files of xkeyboard-config under `{args.xkb}`, of Debian's",
        f"//!   `xkb-data` {version_of('xkb-data')}, compiled by `xkbcomp` {xkbcomp_version}",
        f"//!   (`x11-xkb-utils` {version_of('x11-xkb-utils')}) from the include names",
        "//!   `pc+<layout>+inet(evdev)` with the key codes `evdev+aliases(qwerty)` and the",
        "//!   types `complete`. The X key code of a compiled keymap is the kernel's key",
        "//!   code plus 8, and the kernel's code is what is here.",
        "//! - Each keysym's character from the comment beside its definition in",
        f"//!   `keysymdef.h` of xorgproto, tag `{args.keysymdef_tag}`, fetched on {fetched}",
        "//!   from `https://gitlab.freedesktop.org/xorg/proto/xorgproto` to",
        f"//!   `{args.keysymdef}` (SHA-256",
        f"//!   `{digest}`). A keysym whose",
        "//!   comment is in parentheses is deprecated or only like the character, and is",
        "//!   left out, and so is one with no character.",
        f"//! - Generated on {datetime.date.today().isoformat()}.",
        "//!",
        "//! What is in a table: The keys of the alphanumeric block (the row of digits,",
        "//! the three rows of letters, the key beside the left Shift, and the space bar)",
        "//! whose type has its levels reached with nothing, Shift, the third-level",
        "//! chooser, and both. The keypad is left out. A character that two keys type",
        "//! is listed on a key every keyboard has before the key beside the left Shift,",
        "//! which a keyboard of 104 keys lacks, then at the lower level, and at one level",
        "//! on the key of the lower code.",
        "//! Levels 3 and 4 are listed only for a layout whose right Alt key is the",
        "//! third-level chooser. A dead key types nothing by itself, so its character is",
        "//! in no table: `dead` names the dead keys a refusal can say that of.",
        "",
        "/// The kernel's code of the right Alt key, which chooses the third level on",
        "/// every layout here that has one.",
        f"pub(crate) const LEVEL3_KEY: u32 = {RIGHT_ALT};",
        "",
        "/// One layout: The name `--layout` takes, the symbols a keymap of it includes,",
        "/// and its keys.",
        "#[derive(Debug, PartialEq, Eq)]",
        "pub(crate) struct LayoutTable {",
        "    pub name: &'static str,",
        "    /// What `xkb_symbols` includes for it.",
        "    pub symbols: &'static str,",
        "    /// Each character with the kernel's code of its key and the level it is at:",
        "    /// 0 with nothing held, 1 with Shift, 2 with the third-level chooser, 3 with",
        "    /// both. Sorted by character.",
        "    pub keys: &'static [(char, u32, u8)],",
        "    /// The characters the layout has only on a dead key, each with the dead",
        "    /// key's keysym. Sorted by character.",
        "    pub dead: &'static [(char, &'static str)],",
        "}",
        "",
    ]
    for layout in LAYOUTS:
        typed, dead, _ = table_of(layout, named, args.xkb)
        only_dead = sorted((SPACING[keysym], keysym) for keysym in dead
                           if keysym in SPACING and SPACING[keysym] not in typed)
        out.append(f"pub(crate) const {layout.upper()}: LayoutTable = LayoutTable {{")
        out.append(f'    name: "{layout}",')
        out.append(f'    symbols: "{symbols_of(layout)}",')
        out.append("    keys: &[")
        for character, (level, code) in sorted(typed.items()):
            out.append(f"        ({rust_char(character)}, {code}, {level}),")
        out.append("    ],")
        out.append("    dead: &[")
        for character, keysym in only_dead:
            out.append(f'        ({rust_char(character)}, "{keysym}"),')
        out.append("    ],")
        out.append("};")
        out.append("")
    out.append("/// Every layout a table was made for.")
    out.append(f"pub(crate) const LAYOUTS: [&LayoutTable; {len(LAYOUTS)}] = ["
               + ", ".join(f"&{layout.upper()}" for layout in LAYOUTS) + "];")
    OUT.write_text("\n".join(out) + "\n")
    print(f"wrote {OUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
