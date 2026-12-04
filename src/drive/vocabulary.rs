//! The one vocabulary every injection route speaks: `key`, `text`, `click`,
//! `move`, `scroll` and `touch`.
//!
//! An action is what a person asked for. It is turned into steps, which are
//! what goes on the wire: A key or a button going down or up, a pointer
//! motion, a turn of the wheel, a finger going down on a touchscreen, moving
//! and coming up. Every route sends the same steps for the same
//! action, so what differs between two routes is the route and nothing else.
//!
//! Keys are kernel key codes (`linux/input-event-codes.h`), which is what
//! libei, the wlroots virtual keyboard and uinput all take. They are not XKB
//! keycodes, which are these plus 8. A character is turned into the key that
//! produces it on a US layout, and this is the only table that does so.
//!
//! What a key then produces is decided by a keymap, and each route has its
//! own answer to whose: The wlroots virtual keyboard uses the keymap its
//! client uploads, so `dsido` uploads `US_KEYMAP`, or the keymap of the
//! layout named with `--layout`, and the text comes out as typed whatever the
//! desktop's layout is. The key of a character on such a layout is read from
//! `layout_tables`, which is generated from xkeyboard-config's symbols. libei and uinput deliver key codes
//! to the compositor, whose active layout decides. Each route records which.

use serde::{Deserialize, Serialize};

use super::layout_tables::{self, LayoutTable};

/// What to inject.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActionKind {
    /// One key, pressed and released
    Key,
    /// Text, as the keys that produce it on a US layout
    Text,
    /// A button, pressed and released
    Click,
    /// A pointer motion, to a position or by an amount
    Move,
    /// Turns of the wheel
    Scroll,
    /// One finger on a touchscreen: A tap, or a drag from one position to another
    Touch,
}

/// A pointer button.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ButtonChoice {
    #[default]
    Left,
    Right,
    Middle,
}

impl ButtonChoice {
    /// The kernel's code for the button.
    pub(crate) fn code(self) -> u32 {
        match self {
            Self::Left => BTN_LEFT,
            Self::Right => BTN_RIGHT,
            Self::Middle => BTN_MIDDLE,
        }
    }
}

/// An action as the command line gives it. It is the same for every route.
#[derive(clap::Args, Debug, Clone)]
pub(crate) struct ActionArgs {
    /// What to inject: One of key, text, click, move and scroll
    #[arg(value_enum)]
    pub action: ActionKind,

    /// key: The key's name (enter, tab, f5, a, ...). text: The text to type. touch: tap or drag
    pub value: Option<String>,

    /// click, move, touch: An absolute position, as x,y inside --extent. touch drag: Where the finger goes down
    #[arg(long, value_name = "x,y")]
    pub at: Option<String>,

    /// touch drag: Where the finger comes up, as x,y inside --extent
    #[arg(long, value_name = "x,y")]
    pub to: Option<String>,

    /// touch drag: How many motions the way from --at to --to is sent as (default: 10)
    #[arg(long, value_name = "n")]
    pub steps: Option<u32>,

    /// touch drag: How long after each motion the next is sent, in milliseconds (default: 10)
    #[arg(long, value_name = "ms")]
    pub step_ms: Option<u64>,

    /// move: A relative motion, as dx,dy. scroll: Wheel notches, as dx,dy (positive is right and down)
    #[arg(long, value_name = "dx,dy", allow_hyphen_values = true)]
    pub by: Option<String>,

    /// click: The button
    #[arg(long, value_enum, default_value_t)]
    pub button: ButtonChoice,

    /// The area absolute positions are in, as width,height
    #[arg(long, value_name = "w,h", default_value = "1920,1080")]
    pub extent: String,

    /// Send nothing until a `dsisee input witness` window says it has the keyboard focus, for this long at most (as 20s), and nothing at all when none has it by then
    #[arg(long, value_name = "DURATION", value_parser = crate::timing::parse_span)]
    pub wait_witness: Option<std::time::Duration>,
}

/// A position in the extent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Point {
    pub x: u32,
    pub y: u32,
}

/// The area absolute positions are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Extent {
    pub width: u32,
    pub height: u32,
}

/// A key by name, with whether Shift is held to produce it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NamedKey {
    pub name: String,
    pub code: u32,
    pub shift: bool,
}

/// What one finger does on a touchscreen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Touch {
    /// Down and up at one position.
    Tap { at: Point },
    /// Down at one position, to another in `motions` motions with `step_ms`
    /// milliseconds after each, and up there.
    Drag {
        from: Point,
        to: Point,
        motions: u32,
        step_ms: u64,
    },
}

impl Touch {
    /// The word of the gesture, as the command line and the record have it.
    pub(crate) fn gesture(self) -> &'static str {
        match self {
            Self::Tap { .. } => "tap",
            Self::Drag { .. } => "drag",
        }
    }
}

/// The one touch point every touch action uses. An action is one finger:
/// Several fingers at once are not in the vocabulary. A step carries the
/// point's number all the same, so that the records need no new form when
/// they are.
pub(crate) const TOUCH_ID: u32 = 0;

/// How many motions a drag is sent as when the line names no count, and the
/// most it may name.
pub(crate) const DRAG_MOTIONS: u32 = 10;
pub(crate) const MOST_DRAG_MOTIONS: u32 = 1000;

/// How long after each motion of a drag the next is sent when the line does
/// not say, in milliseconds, and the longest it may say: The longest pause
/// the uinput helper takes in a request. A drag is never written in one
/// burst, so the least is one.
pub(crate) const DRAG_STEP_MS: u64 = 10;
pub(crate) const MOST_DRAG_STEP_MS: u64 = 1000;

/// What a person asked to have injected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    Key(NamedKey),
    Text(String),
    Click {
        button: ButtonChoice,
        at: Option<Point>,
    },
    MoveTo(Point),
    MoveBy {
        dx: i32,
        dy: i32,
    },
    Scroll {
        dx: i32,
        dy: i32,
    },
    Touch(Touch),
}

impl Action {
    /// The word of the vocabulary the action is.
    pub(crate) fn word(&self) -> &'static str {
        match self {
            Self::Key(_) => "key",
            Self::Text(_) => "text",
            Self::Click { .. } => "click",
            Self::MoveTo(_) | Self::MoveBy { .. } => "move",
            Self::Scroll { .. } => "scroll",
            Self::Touch(_) => "touch",
        }
    }
}

/// One thing sent on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Step {
    Key {
        code: u32,
        pressed: bool,
    },
    /// The modifier state after the key before it, as the XKB mask of the
    /// modifiers held down. A route whose receiver works the state out from
    /// the keys sends nothing for this step; the wlroots virtual keyboard has
    /// to be told.
    Modifiers {
        depressed: u32,
    },
    Button {
        code: u32,
        pressed: bool,
    },
    MotionAbsolute {
        x: u32,
        y: u32,
    },
    Motion {
        dx: i32,
        dy: i32,
    },
    /// Wheel notches on one axis. Positive is down, or right.
    Scroll {
        horizontal: bool,
        notches: i32,
    },
    /// A finger going down on a touchscreen, at a position in the extent.
    /// `id` names the touch point until it comes up.
    TouchDown {
        id: u32,
        x: u32,
        y: u32,
    },
    /// A finger that is down moving to another position.
    TouchMotion {
        id: u32,
        x: u32,
        y: u32,
    },
    /// A finger coming up.
    TouchUp {
        id: u32,
    },
    /// Nothing is sent: The time a receiver is given between two steps.
    Pause {
        ms: u64,
    },
}

impl Step {
    /// The member name of the step's record, the same on every route. A
    /// pause is not sent and has none.
    pub(crate) fn member(self) -> Option<&'static str> {
        match self {
            Self::Key { .. } => Some("key"),
            Self::Modifiers { .. } => Some("modifiers"),
            Self::Button { .. } => Some("button"),
            Self::MotionAbsolute { .. } => Some("motion_absolute"),
            Self::Motion { .. } => Some("motion"),
            Self::Scroll { .. } => Some("scroll"),
            Self::TouchDown { .. } => Some("touch_down"),
            Self::TouchMotion { .. } => Some("touch_motion"),
            Self::TouchUp { .. } => Some("touch_up"),
            Self::Pause { .. } => None,
        }
    }
}

/// An action as steps, and the characters of a text that have no key.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Plan {
    pub steps: Vec<Step>,
    /// Characters the layout's table cannot type, which are not sent.
    pub skipped: String,
    /// Characters whose key is in the plan.
    pub typed: String,
    /// Each character that was refused, once, with why the layout cannot
    /// type it.
    pub refused: Vec<(char, String)>,
}

pub(crate) const BTN_LEFT: u32 = 0x110;
pub(crate) const BTN_RIGHT: u32 = 0x111;
pub(crate) const BTN_MIDDLE: u32 = 0x112;
pub(crate) const KEY_LEFTSHIFT: u32 = 42;

/// The XKB mask of Shift. Shift is the first real modifier, and a keymap
/// built from the standard types, which the uploaded `US_KEYMAP` is, gives it
/// bit 0.
pub(crate) const SHIFT_MASK: u32 = 1;

/// The XKB mask of the third-level chooser. The keymaps the layout tables
/// were generated from map it to Mod5, the eighth real modifier, which a
/// keymap built from the standard types gives bit 7.
pub(crate) const LEVEL3_MASK: u32 = 0x80;

/// How long a key or a button stays down, and how long a receiver is given
/// after a motion before the button follows.
const HOLD_MS: u64 = 30;
/// Between two characters of a text.
const BETWEEN_KEYS_MS: u64 = 20;

/// The keymap `dsido` uploads to a wlroots virtual keyboard: The US layout,
/// by the names of the pieces the XKB data on the compositor's machine holds.
/// The compositor compiles it, so nothing here needs an XKB library, and the
/// key codes of this module then mean what the tables below say.
#[cfg(any(test, feature = "input"))]
pub(crate) const US_KEYMAP: &str = "xkb_keymap {\n\
    \txkb_keycodes { include \"evdev+aliases(qwerty)\" };\n\
    \txkb_types { include \"complete\" };\n\
    \txkb_compat { include \"complete\" };\n\
    \txkb_symbols { include \"pc+us+inet(evdev)\" };\n\
    \txkb_geometry { include \"pc(pc105)\" };\n\
    };\n";

/// The keymap of a layout as `dsido` uploads it: By include names, with the
/// symbols the layout's table was generated from.
#[cfg(any(test, feature = "input"))]
pub(crate) fn keymap_text(symbols: &str) -> String {
    US_KEYMAP.replacen(layout_tables::US.symbols, symbols, 1)
}

/// What an uploaded keymap is, in the words of the rules it was made from.
#[cfg(any(test, feature = "input"))]
pub(crate) fn keymap_name(layout: &str) -> String {
    format!("rules evdev, model pc105, layout {layout}")
}

/// The table of a layout named on a command line, as `layout` or
/// `layout,variant`. A name no table was generated for is refused with the
/// names there are.
pub(crate) fn layout_named(spec: &str) -> Result<&'static LayoutTable, String> {
    let name = match spec.split_once(',') {
        Some((layout, variant)) if !variant.is_empty() => format!("{layout}({variant})"),
        Some((layout, _)) => layout.to_owned(),
        None => spec.to_owned(),
    };
    layout_tables::LAYOUTS
        .iter()
        .copied()
        .find(|table| table.name == name)
        .ok_or_else(|| {
            let known: Vec<&str> = layout_tables::LAYOUTS.iter().map(|t| t.name).collect();
            format!(
                "no table was generated for the layout `{name}`: The layouts are {}. A table is \
                 generated from xkeyboard-config's symbols by scripts/make-layout-tables.py",
                known.join(", ")
            )
        })
}

/// What is held while a key is struck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Held {
    pub shift: bool,
    /// The third-level chooser, which is the right Alt key.
    pub level3: bool,
}

/// The key that types a character on a layout, and what is held for it, or
/// why the layout cannot type it. Enter and Tab are the same key on every
/// layout.
pub(crate) fn layout_key(table: &LayoutTable, ch: char) -> Result<(u32, Held), String> {
    match ch {
        '\n' => return Ok((28, Held::default())),
        '\t' => return Ok((15, Held::default())),
        _ => {}
    }
    if let Ok(found) = table.keys.binary_search_by_key(&ch, |(typed, _, _)| *typed) {
        let (_, code, level) = table.keys[found];
        return Ok((
            code,
            Held {
                shift: level & 1 == 1,
                level3: level >= 2,
            },
        ));
    }
    Err(match table.dead.iter().find(|(typed, _)| *typed == ch) {
        Some((_, keysym)) => format!(
            "on the layout {} it is a dead key ({keysym}), which types nothing by itself, \
                 and no sequence of keys is composed for it",
            table.name
        ),
        None => format!("the layout {} has no key for it", table.name),
    })
}

/// Key codes of the three letter rows. The codes follow the physical rows of
/// the keyboard, not the alphabet: `KEY_Q` to `KEY_P` are 16 to 25, `KEY_A`
/// to `KEY_L` are 30 to 38, `KEY_Z` to `KEY_M` are 44 to 50.
const LETTER_ROWS: [(&str, u32); 3] = [("qwertyuiop", 16), ("asdfghjkl", 30), ("zxcvbnm", 44)];

/// The keys that produce a character without and with Shift, in the order of
/// their codes on a US keyboard.
const CHARACTER_KEYS: [(char, char, u32); 21] = [
    ('1', '!', 2),
    ('2', '@', 3),
    ('3', '#', 4),
    ('4', '$', 5),
    ('5', '%', 6),
    ('6', '^', 7),
    ('7', '&', 8),
    ('8', '*', 9),
    ('9', '(', 10),
    ('0', ')', 11),
    ('-', '_', 12),
    ('=', '+', 13),
    ('[', '{', 26),
    (']', '}', 27),
    (';', ':', 39),
    ('\'', '"', 40),
    ('`', '~', 41),
    ('\\', '|', 43),
    (',', '<', 51),
    ('.', '>', 52),
    ('/', '?', 53),
];

/// Keys that have a name and produce no character of their own, or produce
/// white space.
const NAMED_KEYS: [(&str, u32); 40] = [
    ("esc", 1),
    ("backspace", 14),
    ("tab", 15),
    ("enter", 28),
    ("leftctrl", 29),
    ("leftshift", KEY_LEFTSHIFT),
    ("rightshift", 54),
    ("leftalt", 56),
    ("space", 57),
    ("capslock", 58),
    ("f1", 59),
    ("f2", 60),
    ("f3", 61),
    ("f4", 62),
    ("f5", 63),
    ("f6", 64),
    ("f7", 65),
    ("f8", 66),
    ("f9", 67),
    ("f10", 68),
    ("f11", 87),
    ("f12", 88),
    ("rightctrl", 97),
    ("rightalt", 100),
    ("home", 102),
    ("up", 103),
    ("pageup", 104),
    ("left", 105),
    ("right", 106),
    ("end", 107),
    ("down", 108),
    ("pagedown", 109),
    ("insert", 110),
    ("delete", 111),
    ("leftmeta", 125),
    ("rightmeta", 126),
    ("menu", 127),
    ("pause", 119),
    ("sysrq", 99),
    ("scrolllock", 70),
];

/// The key code that produces a lowercase ASCII letter on a US layout.
fn letter_key(lower: char) -> Option<u32> {
    LETTER_ROWS.iter().find_map(|(row, first_code)| {
        let position = row.chars().position(|c| c == lower)?;
        Some(first_code + u32::try_from(position).ok()?)
    })
}

/// The key that produces a character on a US layout, and whether Shift is
/// held.
pub(crate) fn us_layout_key(ch: char) -> Option<(u32, bool)> {
    if ch.is_ascii_alphabetic() {
        return Some((
            letter_key(ch.to_ascii_lowercase())?,
            ch.is_ascii_uppercase(),
        ));
    }
    match ch {
        ' ' => return Some((57, false)),
        '\n' => return Some((28, false)),
        '\t' => return Some((15, false)),
        _ => {}
    }
    CHARACTER_KEYS.iter().find_map(|(plain, shifted, code)| {
        if ch == *plain {
            Some((*code, false))
        } else if ch == *shifted {
            Some((*code, true))
        } else {
            None
        }
    })
}

/// The name a key code has in this vocabulary, for a record. A code no table
/// here holds has none.
pub(crate) fn key_name(code: u32) -> Option<String> {
    if let Some((name, _)) = NAMED_KEYS.iter().find(|(_, known)| *known == code) {
        return Some((*name).to_owned());
    }
    if let Some((plain, _, _)) = CHARACTER_KEYS.iter().find(|(_, _, known)| *known == code) {
        return Some(plain.to_string());
    }
    LETTER_ROWS.iter().find_map(|(row, first_code)| {
        let offset = usize::try_from(code.checked_sub(*first_code)?).ok()?;
        row.chars().nth(offset).map(|letter| letter.to_string())
    })
}

/// The name of a button code.
pub(crate) fn button_name(code: u32) -> Option<&'static str> {
    match code {
        BTN_LEFT => Some("left"),
        BTN_RIGHT => Some("right"),
        BTN_MIDDLE => Some("middle"),
        _ => None,
    }
}

/// A key by the name a person gives it: One of the named keys, or the one
/// character the key produces.
fn named_key(name: &str) -> Result<NamedKey, String> {
    let lower = name.to_ascii_lowercase();
    if let Some((known, code)) = NAMED_KEYS.iter().find(|(known, _)| *known == lower) {
        return Ok(NamedKey {
            name: (*known).to_owned(),
            code: *code,
            shift: false,
        });
    }
    let mut characters = name.chars();
    if let (Some(only), None) = (characters.next(), characters.next())
        && let Some((code, shift)) = us_layout_key(only)
    {
        return Ok(NamedKey {
            name: only.to_string(),
            code,
            shift,
        });
    }
    let known: Vec<&str> = NAMED_KEYS.iter().map(|(known, _)| *known).collect();
    Err(format!(
        "`{name}` is not a key this vocabulary names. A key is one character of the US layout, \
         or one of: {}",
        known.join(", ")
    ))
}

fn pair<T: std::str::FromStr>(text: &str, flag: &str) -> Result<(T, T), String> {
    let wrong = || format!("{flag} takes two whole numbers separated by a comma, and got `{text}`");
    let (first, second) = text.split_once(',').ok_or_else(wrong)?;
    Ok((
        first.trim().parse().map_err(|_| wrong())?,
        second.trim().parse().map_err(|_| wrong())?,
    ))
}

fn point(text: &str, extent: Extent) -> Result<Point, String> {
    let (x, y) = pair::<u32>(text, "--at")?;
    if x >= extent.width || y >= extent.height {
        return Err(format!(
            "--at {x},{y} is outside the extent {},{} (--extent)",
            extent.width, extent.height
        ));
    }
    Ok(Point { x, y })
}

fn refuse_unused(args: &ActionArgs, word: &str, at: bool, by: bool) -> Result<(), String> {
    if !at && args.at.is_some() {
        return Err(format!("{word} takes no --at"));
    }
    if !by && args.by.is_some() {
        return Err(format!("{word} takes no --by"));
    }
    if word != "touch" && (args.to.is_some() || args.steps.is_some() || args.step_ms.is_some()) {
        return Err(format!(
            "{word} takes no --to, no --steps and no --step-ms: They are of touch drag"
        ));
    }
    Ok(())
}

/// The touch a command line names: `tap` with a position, or `drag` with
/// the two ends of its way and how many motions it is sent as.
fn touch(args: &ActionArgs, extent: Extent) -> Result<Touch, String> {
    refuse_unused(args, "touch", true, false)?;
    let position = |given: &Option<String>, flag: &str, what: &str| {
        let text = given
            .as_deref()
            .ok_or_else(|| format!("touch {what} needs {flag} x,y"))?;
        point(text, extent).map_err(|why| why.replacen("--at", flag, 1))
    };
    match args.value.as_deref() {
        Some("tap") => {
            if args.to.is_some() || args.steps.is_some() || args.step_ms.is_some() {
                return Err(
                    "touch tap takes no --to, no --steps and no --step-ms: They are of touch drag"
                        .to_owned(),
                );
            }
            Ok(Touch::Tap {
                at: position(&args.at, "--at", "tap")?,
            })
        }
        Some("drag") => {
            let motions = args.steps.unwrap_or(DRAG_MOTIONS);
            if motions == 0 || motions > MOST_DRAG_MOTIONS {
                return Err(format!(
                    "--steps {motions} is no way to send a drag: It has to be from 1 to \
                     {MOST_DRAG_MOTIONS}"
                ));
            }
            let step_ms = args.step_ms.unwrap_or(DRAG_STEP_MS);
            if step_ms == 0 || step_ms > MOST_DRAG_STEP_MS {
                return Err(format!(
                    "--step-ms {step_ms} is no way to space a drag: It has to be from 1 to \
                     {MOST_DRAG_STEP_MS}"
                ));
            }
            Ok(Touch::Drag {
                from: position(&args.at, "--at", "drag")?,
                to: position(&args.to, "--to", "drag")?,
                motions,
                step_ms,
            })
        }
        Some(other) => Err(format!(
            "touch takes tap or drag, and got `{other}`: dsido <route> inject touch tap --at x,y, \
             or touch drag --at x,y --to x,y"
        )),
        None => Err(
            "touch needs a gesture: dsido <route> inject touch tap --at x,y, or touch drag --at \
             x,y --to x,y"
                .to_owned(),
        ),
    }
}

/// The position of motion `step` of `motions` on the straight way from one
/// point to another, the last one being the end itself.
fn along(from: Point, to: Point, step: u32, motions: u32) -> Point {
    let between = |a: u32, b: u32| {
        let (a, b) = (i64::from(a), i64::from(b));
        let at = a + (b - a) * i64::from(step) / i64::from(motions.max(1));
        u32::try_from(at).unwrap_or(0)
    };
    Point {
        x: between(from.x, to.x),
        y: between(from.y, to.y),
    }
}

/// The steps of a touch: The finger down, held, moved where the gesture
/// moves it, and up.
fn touch_steps(steps: &mut Vec<Step>, touch: Touch) {
    let (from, way) = match touch {
        Touch::Tap { at } => (at, None),
        Touch::Drag {
            from,
            to,
            motions,
            step_ms,
        } => (from, Some((to, motions, step_ms))),
    };
    steps.push(Step::TouchDown {
        id: TOUCH_ID,
        x: from.x,
        y: from.y,
    });
    steps.push(Step::Pause { ms: HOLD_MS });
    if let Some((to, motions, step_ms)) = way {
        for step in 1..=motions {
            let at = along(from, to, step, motions);
            steps.push(Step::TouchMotion {
                id: TOUCH_ID,
                x: at.x,
                y: at.y,
            });
            // Each motion is a frame of its own with time after it, so a
            // receiver sees a finger that moves and not one that jumps.
            steps.push(Step::Pause { ms: step_ms });
        }
    }
    steps.push(Step::TouchUp { id: TOUCH_ID });
}

/// The action and the extent a command line names, or what is wrong with it.
/// Nothing is defaulted that changes what is sent: A key needs its name and a
/// text needs its text.
pub(crate) fn parse(args: &ActionArgs) -> Result<(Action, Extent), String> {
    let (width, height) = pair::<u32>(&args.extent, "--extent")?;
    if width == 0 || height == 0 {
        return Err("--extent needs a width and a height above zero".to_owned());
    }
    let extent = Extent { width, height };
    let value_for = |word: &str, what: &str| {
        args.value
            .clone()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("{word} needs {what}: dsido <route> inject {word} <{what}>"))
    };
    let no_value = |word: &str| match &args.value {
        Some(value) => Err(format!("{word} takes no value, and got `{value}`")),
        None => Ok(()),
    };
    let action = match args.action {
        ActionKind::Key => {
            refuse_unused(args, "key", false, false)?;
            Action::Key(named_key(&value_for("key", "name")?)?)
        }
        ActionKind::Text => {
            refuse_unused(args, "text", false, false)?;
            Action::Text(value_for("text", "text")?)
        }
        ActionKind::Click => {
            no_value("click")?;
            refuse_unused(args, "click", true, false)?;
            Action::Click {
                button: args.button,
                at: args.at.as_deref().map(|at| point(at, extent)).transpose()?,
            }
        }
        ActionKind::Move => {
            no_value("move")?;
            match (&args.at, &args.by) {
                (Some(at), None) => Action::MoveTo(point(at, extent)?),
                (None, Some(by)) => {
                    let (dx, dy) = pair::<i32>(by, "--by")?;
                    Action::MoveBy { dx, dy }
                }
                _ => return Err("move needs exactly one of --at x,y and --by dx,dy".to_owned()),
            }
        }
        ActionKind::Scroll => {
            no_value("scroll")?;
            refuse_unused(args, "scroll", false, true)?;
            let by = args
                .by
                .as_deref()
                .ok_or("scroll needs --by dx,dy, in wheel notches")?;
            let (dx, dy) = pair::<i32>(by, "--by")?;
            if dx == 0 && dy == 0 {
                return Err("scroll --by 0,0 scrolls nothing".to_owned());
            }
            Action::Scroll { dx, dy }
        }
        ActionKind::Touch => Action::Touch(touch(args, extent)?),
    };
    Ok((action, extent))
}

/// One key going down and up, with what it needs held around it: Shift, the
/// third-level chooser, or both. Each key that is held is followed by the
/// modifier state it makes, which a route that has to send it sends.
fn stroke(steps: &mut Vec<Step>, code: u32, held: Held) {
    let holds = [
        (held.shift, KEY_LEFTSHIFT, SHIFT_MASK),
        (held.level3, layout_tables::LEVEL3_KEY, LEVEL3_MASK),
    ];
    let mut depressed = 0;
    for (_, key, mask) in holds.iter().filter(|(wanted, _, _)| *wanted) {
        depressed |= mask;
        steps.push(Step::Key {
            code: *key,
            pressed: true,
        });
        steps.push(Step::Modifiers { depressed });
    }
    steps.push(Step::Key {
        code,
        pressed: true,
    });
    steps.push(Step::Pause { ms: HOLD_MS });
    steps.push(Step::Key {
        code,
        pressed: false,
    });
    for (_, key, mask) in holds.iter().rev().filter(|(wanted, _, _)| *wanted) {
        depressed &= !mask;
        steps.push(Step::Key {
            code: *key,
            pressed: false,
        });
        steps.push(Step::Modifiers { depressed });
    }
}

/// The key of a character, on the layout named or, with none, on the US
/// layout by the table this module has always had.
fn key_of(layout: Option<&LayoutTable>, ch: char) -> Result<(u32, Held), String> {
    match layout {
        Some(table) => layout_key(table, ch),
        None => us_layout_key(ch)
            .map(|(code, shift)| {
                (
                    code,
                    Held {
                        shift,
                        level3: false,
                    },
                )
            })
            .ok_or_else(|| "the US layout table has no key for it".to_owned()),
    }
}

/// The steps an action is sent as, on the US layout.
#[cfg(test)]
pub(crate) fn plan(action: &Action) -> Plan {
    plan_on(action, None)
}

/// The steps an action is sent as. A text is typed with the keys of
/// `layout`, and a character that layout cannot type is refused: It is left
/// out, and named with why.
pub(crate) fn plan_on(action: &Action, layout: Option<&LayoutTable>) -> Plan {
    let mut plan = Plan::default();
    let steps = &mut plan.steps;
    match action {
        Action::Key(key) => stroke(
            steps,
            key.code,
            Held {
                shift: key.shift,
                level3: false,
            },
        ),
        Action::Text(text) => {
            for ch in text.chars() {
                let (code, held) = match key_of(layout, ch) {
                    Ok(found) => found,
                    Err(why) => {
                        plan.skipped.push(ch);
                        if !plan.refused.iter().any(|(refused, _)| *refused == ch) {
                            plan.refused.push((ch, why));
                        }
                        continue;
                    }
                };
                if !plan.typed.is_empty() {
                    steps.push(Step::Pause {
                        ms: BETWEEN_KEYS_MS,
                    });
                }
                stroke(steps, code, held);
                plan.typed.push(ch);
            }
        }
        Action::Click { button, at } => {
            if let Some(at) = at {
                steps.push(Step::MotionAbsolute { x: at.x, y: at.y });
                steps.push(Step::Pause { ms: HOLD_MS });
            }
            steps.push(Step::Button {
                code: button.code(),
                pressed: true,
            });
            steps.push(Step::Pause { ms: HOLD_MS });
            steps.push(Step::Button {
                code: button.code(),
                pressed: false,
            });
        }
        Action::MoveTo(to) => steps.push(Step::MotionAbsolute { x: to.x, y: to.y }),
        Action::MoveBy { dx, dy } => steps.push(Step::Motion { dx: *dx, dy: *dy }),
        Action::Scroll { dx, dy } => {
            for (horizontal, notches) in [(false, *dy), (true, *dx)] {
                if notches != 0 {
                    steps.push(Step::Scroll {
                        horizontal,
                        notches,
                    });
                }
            }
        }
        Action::Touch(touch) => touch_steps(steps, *touch),
    }
    plan
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    /// Every letter against its value in `/usr/include/linux/input-event-codes.h`.
    const KERNEL_LETTER_CODES: [(char, u32); 26] = [
        ('q', 16),
        ('w', 17),
        ('e', 18),
        ('r', 19),
        ('t', 20),
        ('y', 21),
        ('u', 22),
        ('i', 23),
        ('o', 24),
        ('p', 25),
        ('a', 30),
        ('s', 31),
        ('d', 32),
        ('f', 33),
        ('g', 34),
        ('h', 35),
        ('j', 36),
        ('k', 37),
        ('l', 38),
        ('z', 44),
        ('x', 45),
        ('c', 46),
        ('v', 47),
        ('b', 48),
        ('n', 49),
        ('m', 50),
    ];

    #[derive(Parser)]
    struct Line {
        #[command(flatten)]
        action: ActionArgs,
    }

    fn parsed(line: &[&str]) -> Result<(Action, Extent), String> {
        let mut full = vec!["dsido"];
        full.extend(line);
        parse(&Line::try_parse_from(full).unwrap().action)
    }

    #[test]
    fn every_letter_maps_to_its_kernel_key_code() {
        for (letter, code) in KERNEL_LETTER_CODES {
            assert_eq!(
                us_layout_key(letter),
                Some((code, false)),
                "lowercase {letter}"
            );
            assert_eq!(
                us_layout_key(letter.to_ascii_uppercase()),
                Some((code, true)),
                "uppercase {letter}"
            );
            assert_eq!(key_name(code), Some(letter.to_string()));
        }
    }

    #[test]
    fn the_letter_table_covers_the_alphabet_once() {
        let mut seen: Vec<char> = KERNEL_LETTER_CODES.iter().map(|(c, _)| *c).collect();
        seen.sort_unstable();
        assert_eq!(seen, ('a'..='z').collect::<Vec<char>>());
    }

    #[test]
    fn digits_punctuation_and_unmapped_characters() {
        assert_eq!(us_layout_key('1'), Some((2, false)));
        assert_eq!(us_layout_key('0'), Some((11, false)));
        assert_eq!(us_layout_key('!'), Some((2, true)));
        assert_eq!(us_layout_key('~'), Some((41, true)));
        assert_eq!(us_layout_key('|'), Some((43, true)));
        assert_eq!(us_layout_key(' '), Some((57, false)));
        assert_eq!(us_layout_key('\n'), Some((28, false)));
        assert_eq!(us_layout_key('é'), None);
    }

    #[test]
    fn no_two_keys_of_the_tables_share_a_code_or_a_name() {
        let mut codes: Vec<u32> = NAMED_KEYS.iter().map(|(_, code)| *code).collect();
        codes.extend(CHARACTER_KEYS.iter().map(|(_, _, code)| *code));
        codes.extend(KERNEL_LETTER_CODES.iter().map(|(_, code)| *code));
        let count = codes.len();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), count);

        let mut names: Vec<&str> = NAMED_KEYS.iter().map(|(name, _)| *name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), NAMED_KEYS.len());
        // The values the kernel's header gives the keys people name most.
        for (name, code) in [("enter", 28), ("esc", 1), ("f11", 87), ("leftmeta", 125)] {
            assert_eq!(named_key(name).unwrap().code, code);
        }
    }

    #[test]
    fn a_key_is_a_name_or_the_character_it_produces() {
        assert_eq!(
            parsed(&["key", "Enter"]).unwrap().0,
            Action::Key(NamedKey {
                name: "enter".to_owned(),
                code: 28,
                shift: false
            })
        );
        let Action::Key(upper) = parsed(&["key", "A"]).unwrap().0 else {
            panic!("a key");
        };
        assert_eq!((upper.code, upper.shift), (30, true));
        assert!(parsed(&["key", "hyper"]).unwrap_err().contains("leftmeta"));
        assert!(parsed(&["key"]).unwrap_err().contains("needs name"));
    }

    #[test]
    fn a_shifted_key_holds_shift_and_says_the_modifier_state() {
        let Action::Key(key) = parsed(&["key", "?"]).unwrap().0 else {
            panic!("a key");
        };
        assert_eq!(
            plan(&Action::Key(key)).steps,
            [
                Step::Key {
                    code: KEY_LEFTSHIFT,
                    pressed: true
                },
                Step::Modifiers { depressed: 1 },
                Step::Key {
                    code: 53,
                    pressed: true
                },
                Step::Pause { ms: 30 },
                Step::Key {
                    code: 53,
                    pressed: false
                },
                Step::Key {
                    code: KEY_LEFTSHIFT,
                    pressed: false
                },
                Step::Modifiers { depressed: 0 },
            ]
        );
    }

    #[test]
    fn text_is_typed_key_by_key_and_what_has_no_key_is_reported() {
        let typed = plan(&Action::Text("hé!".to_owned()));
        assert_eq!(typed.typed, "h!");
        assert_eq!(typed.skipped, "é");
        let keys: Vec<(u32, bool)> = typed
            .steps
            .iter()
            .filter_map(|step| match step {
                Step::Key { code, pressed } => Some((*code, *pressed)),
                _ => None,
            })
            .collect();
        assert_eq!(
            keys,
            [
                (35, true),
                (35, false),
                (42, true),
                (2, true),
                (2, false),
                (42, false)
            ]
        );
    }

    #[test]
    fn a_click_moves_first_when_it_is_given_a_position() {
        let (action, extent) = parsed(&["click", "--at", "640,400", "--button", "right"]).unwrap();
        assert_eq!(
            extent,
            Extent {
                width: 1920,
                height: 1080
            }
        );
        let members: Vec<&str> = plan(&action)
            .steps
            .iter()
            .filter_map(|step| step.member())
            .collect();
        assert_eq!(members, ["motion_absolute", "button", "button"]);
        assert!(plan(&action).steps.contains(&Step::Button {
            code: BTN_RIGHT,
            pressed: true
        }));

        // Without a position the pointer stays where it is.
        let in_place = plan(&parsed(&["click"]).unwrap().0);
        assert_eq!(in_place.steps.len(), 3);
        assert!(
            parsed(&["click", "--at", "1920,10"])
                .unwrap_err()
                .contains("outside the extent")
        );
    }

    #[test]
    fn a_move_is_absolute_or_relative_and_never_both() {
        assert_eq!(
            parsed(&["move", "--at", "10,20"]).unwrap().0,
            Action::MoveTo(Point { x: 10, y: 20 })
        );
        assert_eq!(
            parsed(&["move", "--by", "-5,7"]).unwrap().0,
            Action::MoveBy { dx: -5, dy: 7 }
        );
        assert!(parsed(&["move"]).is_err());
        assert!(parsed(&["move", "--at", "1,1", "--by", "1,1"]).is_err());
        assert!(parsed(&["move", "--at", "left"]).is_err());
    }

    #[test]
    fn a_scroll_is_notches_on_each_axis_that_has_any() {
        let down = plan(&parsed(&["scroll", "--by", "0,3"]).unwrap().0);
        assert_eq!(
            down.steps,
            [Step::Scroll {
                horizontal: false,
                notches: 3
            }]
        );
        let both = plan(&parsed(&["scroll", "--by", "-1,2"]).unwrap().0);
        assert_eq!(both.steps.len(), 2);
        assert!(parsed(&["scroll"]).is_err());
        assert!(parsed(&["scroll", "--by", "0,0"]).is_err());
        assert!(parsed(&["scroll", "--at", "1,1", "--by", "0,1"]).is_err());
    }

    #[test]
    fn what_an_action_does_not_take_is_refused_and_not_ignored() {
        assert!(parsed(&["text", "hi", "--at", "1,1"]).is_err());
        assert!(parsed(&["click", "here"]).is_err());
        assert!(parsed(&["text"]).is_err());
        assert!(parsed(&["move", "--at", "1,1", "--extent", "0,10"]).is_err());
    }

    #[test]
    fn the_keymap_names_the_us_layout_and_is_one_xkb_keymap() {
        assert!(US_KEYMAP.starts_with("xkb_keymap {"));
        assert!(US_KEYMAP.contains("pc+us+inet(evdev)"));
        assert!(US_KEYMAP.contains("evdev+aliases(qwerty)"));
        assert!(US_KEYMAP.trim_end().ends_with("};"));
        assert_eq!(US_KEYMAP.matches("include").count(), 5);
    }

    #[test]
    fn a_step_survives_being_sent_to_the_helper() {
        let steps = vec![
            Step::Key {
                code: 30,
                pressed: true,
            },
            Step::Scroll {
                horizontal: true,
                notches: -2,
            },
            Step::Pause { ms: 30 },
        ];
        let text = serde_json::to_string(&steps).unwrap();
        assert!(text.contains("\"key\""));
        assert_eq!(serde_json::from_str::<Vec<Step>>(&text).unwrap(), steps);
    }
    use super::layout_tables::{DE, FR, GB, LAYOUTS, US};

    fn held(shift: bool, level3: bool) -> Held {
        Held { shift, level3 }
    }

    #[test]
    fn the_generated_us_table_is_the_table_this_module_has_always_typed_with() {
        // Two tables made two ways: One written here against the kernel's
        // key codes, one generated from xkeyboard-config's symbols.
        for ch in (' '..='~').chain(['\n', '\t']) {
            let built_in = us_layout_key(ch).map(|(code, shift)| (code, held(shift, false)));
            assert_eq!(layout_key(&US, ch).ok(), built_in, "{ch:?}");
        }
        // The US layout has no third level and no dead key.
        assert!(US.keys.iter().all(|(_, _, level)| *level < 2));
        assert_eq!(US.dead, []);
        assert_eq!(keymap_text(US.symbols), US_KEYMAP);
        assert_eq!(keymap_name(US.name), "rules evdev, model pc105, layout us");
    }

    #[test]
    fn each_layout_types_its_own_letters_where_its_own_keyboard_has_them() {
        // QWERTZ: Z and Y change places.
        assert_eq!(layout_key(&DE, 'z'), Ok((21, held(false, false))));
        assert_eq!(layout_key(&DE, 'y'), Ok((44, held(false, false))));
        assert_eq!(layout_key(&DE, 'Z'), Ok((21, held(true, false))));
        assert_eq!(layout_key(&DE, '\u{df}'), Ok((12, held(false, false))));
        // AZERTY: A and Q change places, and so do Z and W. The digits are
        // on the second level and an e with an acute accent on the first.
        assert_eq!(layout_key(&FR, 'a'), Ok((16, held(false, false))));
        assert_eq!(layout_key(&FR, 'q'), Ok((30, held(false, false))));
        assert_eq!(layout_key(&FR, 'z'), Ok((17, held(false, false))));
        assert_eq!(layout_key(&FR, '1'), Ok((2, held(true, false))));
        assert_eq!(layout_key(&FR, '\u{e9}'), Ok((3, held(false, false))));
        // The pound sign is Shift and 3 on a British keyboard, and the at
        // sign is where the US layout has the double quote.
        assert_eq!(layout_key(&GB, '\u{a3}'), Ok((4, held(true, false))));
        assert_eq!(layout_key(&GB, '@'), Ok((40, held(true, false))));
        assert_eq!(layout_key(&GB, '#'), Ok((43, held(false, false))));
        // Enter and Tab are one key on every layout.
        for table in LAYOUTS {
            assert_eq!(layout_key(table, '\n'), Ok((28, Held::default())));
            assert_eq!(layout_key(table, '\t'), Ok((15, Held::default())));
            assert_eq!(layout_key(table, ' '), Ok((57, Held::default())));
        }
    }

    #[test]
    fn the_third_level_is_reached_with_the_right_alt_key_and_its_modifier_state() {
        // The at sign on a German keyboard: AltGr and Q.
        assert_eq!(layout_key(&DE, '@'), Ok((16, held(false, true))));
        assert_eq!(layout_key(&DE, '\u{20ac}'), Ok((18, held(false, true))));
        let at = plan_on(&Action::Text("@".to_owned()), Some(&DE));
        assert_eq!(at.typed, "@");
        let key = |code, pressed| Step::Key { code, pressed };
        assert_eq!(
            at.steps,
            [
                key(layout_tables::LEVEL3_KEY, true),
                Step::Modifiers {
                    depressed: LEVEL3_MASK
                },
                key(16, true),
                Step::Pause { ms: HOLD_MS },
                key(16, false),
                key(layout_tables::LEVEL3_KEY, false),
                Step::Modifiers { depressed: 0 },
            ]
        );
        // The fourth level holds both, and lets them go in reverse.
        assert_eq!(layout_key(&DE, '\u{a3}'), Ok((4, held(true, true))));
        let pound = plan_on(&Action::Text("\u{a3}".to_owned()), Some(&DE));
        let masks: Vec<u32> = pound
            .steps
            .iter()
            .filter_map(|step| match step {
                Step::Modifiers { depressed } => Some(*depressed),
                _ => None,
            })
            .collect();
        assert_eq!(masks, [SHIFT_MASK, SHIFT_MASK | LEVEL3_MASK, SHIFT_MASK, 0]);
    }

    #[test]
    fn a_character_a_layout_cannot_type_is_refused_and_named_with_why() {
        // The circumflex is a dead key on a German keyboard: It types
        // nothing by itself, and nothing is composed.
        let dead = layout_key(&DE, '^').unwrap_err();
        assert!(
            dead.contains("it is a dead key (dead_circumflex)"),
            "{dead}"
        );
        assert!(dead.contains("no sequence of keys is composed"), "{dead}");
        // A character with an accent that only a dead key and a letter make.
        let none = layout_key(&DE, '\u{e9}').unwrap_err();
        assert_eq!(none, "the layout de has no key for it");
        assert!(layout_key(&US, '\u{a3}').is_err());

        let german = plan_on(&Action::Text("Zy^@^\u{e9}".to_owned()), Some(&DE));
        assert_eq!(german.typed, "Zy@");
        assert_eq!(german.skipped, "^^\u{e9}");
        // Each refused character is named once.
        let named: Vec<char> = german.refused.iter().map(|(ch, _)| *ch).collect();
        assert_eq!(named, ['^', '\u{e9}']);
        // Without a layout the text is typed on the US table, as before.
        let us = plan(&Action::Text("a\u{e9}".to_owned()));
        assert_eq!((us.typed.as_str(), us.skipped.as_str()), ("a", "\u{e9}"));
        assert_eq!(us.refused[0].1, "the US layout table has no key for it");
    }

    #[test]
    fn a_layout_is_named_as_xkb_names_it_and_one_with_no_table_is_refused() {
        assert_eq!(layout_named("de").unwrap().symbols, "pc+de+inet(evdev)");
        assert_eq!(layout_named("gb,").unwrap().name, "gb");
        let variant = layout_named("de,nodeadkeys").unwrap_err();
        assert!(variant.contains("`de(nodeadkeys)`"), "{variant}");
        assert!(variant.contains("us, gb, de, fr"), "{variant}");
        assert!(
            variant.contains("scripts/make-layout-tables.py"),
            "{variant}"
        );
        assert!(layout_named("xx").is_err());
        assert!(keymap_text(DE.symbols).contains("include \"pc+de+inet(evdev)\""));
    }

    #[test]
    fn every_table_is_sorted_by_character_and_names_only_kernel_key_codes_of_the_block() {
        for table in LAYOUTS {
            assert!(
                table.keys.windows(2).all(|pair| pair[0].0 < pair[1].0),
                "{}",
                table.name
            );
            assert!(table.dead.windows(2).all(|pair| pair[0].0 < pair[1].0));
            // The digit row, the letter rows, the key beside the left Shift
            // and the space bar: Codes 2 to 57 and 86.
            assert!(
                table
                    .keys
                    .iter()
                    .all(|(_, code, level)| (*code == 86 || (2..=57).contains(code)) && *level < 4),
                "{}",
                table.name
            );
            // No character is both typed and named as only on a dead key.
            for (ch, _) in table.dead {
                assert!(layout_key(table, *ch).is_err(), "{} {ch:?}", table.name);
            }
        }
    }

    #[test]
    fn a_tap_is_one_finger_down_held_and_up_at_one_position() {
        let (action, _) = parsed(&["touch", "tap", "--at", "640,400"]).unwrap();
        assert_eq!(
            action,
            Action::Touch(Touch::Tap {
                at: Point { x: 640, y: 400 }
            })
        );
        assert_eq!(action.word(), "touch");
        assert_eq!(
            plan(&action).steps,
            [
                Step::TouchDown {
                    id: TOUCH_ID,
                    x: 640,
                    y: 400
                },
                Step::Pause { ms: 30 },
                Step::TouchUp { id: TOUCH_ID },
            ]
        );
    }

    #[test]
    fn a_drag_goes_down_at_one_end_and_reaches_the_other_with_its_last_motion() {
        let (action, _) = parsed(&[
            "touch", "drag", "--at", "100,200", "--to", "500,100", "--steps", "4",
        ])
        .unwrap();
        let sent: Vec<Step> = plan(&action)
            .steps
            .into_iter()
            .filter(|step| step.member().is_some())
            .collect();
        assert_eq!(
            sent,
            [
                Step::TouchDown {
                    id: 0,
                    x: 100,
                    y: 200
                },
                Step::TouchMotion {
                    id: 0,
                    x: 200,
                    y: 175
                },
                Step::TouchMotion {
                    id: 0,
                    x: 300,
                    y: 150
                },
                Step::TouchMotion {
                    id: 0,
                    x: 400,
                    y: 125
                },
                Step::TouchMotion {
                    id: 0,
                    x: 500,
                    y: 100
                },
                Step::TouchUp { id: 0 },
            ]
        );
        let members: Vec<&str> = sent.iter().filter_map(|step| step.member()).collect();
        assert_eq!(members[0], "touch_down");
        assert_eq!(members[1], "touch_motion");
        assert_eq!(members[5], "touch_up");

        // Without --steps a drag is ten motions.
        let (unnamed, _) = parsed(&["touch", "drag", "--at", "0,0", "--to", "10,10"]).unwrap();
        assert_eq!(
            unnamed,
            Action::Touch(Touch::Drag {
                from: Point { x: 0, y: 0 },
                to: Point { x: 10, y: 10 },
                motions: DRAG_MOTIONS,
                step_ms: DRAG_STEP_MS,
            })
        );
    }

    #[test]
    fn a_drags_motions_are_spaced_by_the_time_the_line_names() {
        let pauses = |line: &[&str]| -> Vec<u64> {
            let (action, _) = parsed(line).unwrap();
            plan(&action)
                .steps
                .into_iter()
                .filter_map(|step| match step {
                    Step::Pause { ms } => Some(ms),
                    _ => None,
                })
                .collect()
        };
        // The hold after the finger went down, and the time after each
        // motion: Ten milliseconds unless the line says otherwise.
        let drag = [
            "touch", "drag", "--at", "0,0", "--to", "30,30", "--steps", "3",
        ];
        assert_eq!(pauses(&drag), [30, 10, 10, 10]);
        let mut slow = drag.to_vec();
        slow.extend(["--step-ms", "50"]);
        assert_eq!(pauses(&slow), [30, 50, 50, 50]);
        // No motion is followed at once by the next step.
        let (action, _) = parsed(&slow).unwrap();
        let steps = plan(&action).steps;
        for pair in steps.windows(2) {
            if matches!(pair[0], Step::TouchMotion { .. }) {
                assert!(matches!(pair[1], Step::Pause { ms: 50 }), "{pair:?}");
            }
        }
    }

    #[test]
    fn a_touch_that_is_not_well_formed_is_refused_with_what_is_wrong() {
        let refused = |line: &[&str]| parsed(line).unwrap_err();
        assert!(refused(&["touch"]).contains("needs a gesture"));
        assert!(refused(&["touch", "swipe", "--at", "1,1"]).contains("tap or drag"));
        assert!(refused(&["touch", "tap"]).contains("needs --at"));
        assert!(refused(&["touch", "tap", "--at", "1,1", "--to", "2,2"]).contains("touch drag"));
        assert!(refused(&["touch", "drag", "--at", "1,1"]).contains("needs --to"));
        assert!(
            refused(&["touch", "drag", "--at", "1,1", "--to", "5000,2"])
                .contains("--to 5000,2 is outside the extent")
        );
        assert!(
            refused(&[
                "touch", "drag", "--at", "1,1", "--to", "2,2", "--steps", "0"
            ])
            .contains("from 1 to 1000")
        );
        assert!(refused(&["touch", "tap", "--at", "1,1", "--by", "1,1"]).contains("no --by"));
        for none in ["0", "1001"] {
            assert!(
                refused(&[
                    "touch",
                    "drag",
                    "--at",
                    "1,1",
                    "--to",
                    "2,2",
                    "--step-ms",
                    none
                ])
                .contains("--step-ms"),
                "{none}"
            );
        }
        // The flags of a drag belong to no other action, and to no tap.
        assert!(refused(&["click", "--to", "2,2"]).contains("no --to"));
        assert!(refused(&["key", "a", "--steps", "3"]).contains("no --steps"));
        assert!(refused(&["key", "a", "--step-ms", "3"]).contains("no --step-ms"));
        assert!(
            refused(&["touch", "tap", "--at", "1,1", "--step-ms", "3"]).contains("no --step-ms")
        );
    }
}
