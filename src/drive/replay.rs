//! Replay: The action an injection capture recorded, read back so that it can
//! be sent again.
//!
//! A `dsido` capture holds what was asked for in its `action` record: The
//! word of the vocabulary, the key or text or position, and the extent. That
//! is enough to plan the same steps again, since the steps of an action are
//! decided by `vocabulary::plan` alone. A replay therefore sends the same
//! stimulus, through the route the command names, which need not be the route
//! the capture came through. What the desktop does with it is whatever that
//! desktop does, and is what a comparison between routes or compositors is
//! after.
//!
//! Nothing here touches the system: This is the pure half. The route's own
//! command sends.

use crate::capture::Capture;
use crate::drive::injection::{Injection, ReplaySource};
use crate::drive::vocabulary::{self, Action, ButtonChoice, Extent, NamedKey, Point, Touch};
use crate::lens::injection::MECHANISM_PREFIX;
use crate::record::{Native, Record};

fn text<'a>(record: &'a Record, key: &str) -> Option<&'a str> {
    record.field(key).and_then(Native::as_str)
}

fn unsigned(value: Option<&Native>) -> Option<u32> {
    value
        .and_then(Native::as_u64)
        .and_then(|n| u32::try_from(n).ok())
}

fn signed(value: Option<&Native>) -> Option<i32> {
    match value? {
        Native::I32(n) => Some(*n),
        Native::I64(n) => i32::try_from(*n).ok(),
        other => other.as_u64().and_then(|n| i32::try_from(n).ok()),
    }
}

fn point(record: &Record) -> Option<Point> {
    Some(Point {
        x: unsigned(record.field("x"))?,
        y: unsigned(record.field("y"))?,
    })
}

fn amount(record: &Record) -> Result<(i32, i32), String> {
    signed(record.field("dx"))
        .zip(signed(record.field("dy")))
        .ok_or_else(|| "its action record has no `dx` and `dy`".to_owned())
}

/// The action an `action` record holds.
fn action_of(record: &Record) -> Result<Action, String> {
    let word = text(record, "action").ok_or("its action record names no action")?;
    match word {
        "key" => {
            let code = unsigned(record.payload.at(&["key", "raw"]))
                .ok_or("its action record has no key code")?;
            let name = record
                .payload
                .at(&["key", "name"])
                .and_then(Native::as_str)
                .map(str::to_owned)
                .or_else(|| vocabulary::key_name(code))
                .unwrap_or_else(|| code.to_string());
            Ok(Action::Key(NamedKey {
                name,
                code,
                shift: matches!(record.field("shift"), Some(Native::Bool(true))),
            }))
        }
        "text" => text(record, "text")
            .map(|text| Action::Text(text.to_owned()))
            .ok_or_else(|| "its action record has no text".to_owned()),
        "click" => {
            let code = unsigned(record.payload.at(&["button", "raw"]))
                .ok_or("its action record has no button code")?;
            let button = [
                ButtonChoice::Left,
                ButtonChoice::Right,
                ButtonChoice::Middle,
            ]
            .into_iter()
            .find(|button| button.code() == code)
            .ok_or_else(|| format!("its button code {code} is none of left, right, middle"))?;
            Ok(Action::Click {
                button,
                at: point(record),
            })
        }
        "move" => match point(record) {
            Some(to) => Ok(Action::MoveTo(to)),
            None => amount(record).map(|(dx, dy)| Action::MoveBy { dx, dy }),
        },
        "scroll" => amount(record).map(|(dx, dy)| Action::Scroll { dx, dy }),
        "touch" => touch_of(record).map(Action::Touch),
        other => Err(format!(
            "its action is `{other}`, which is no word of this build's vocabulary"
        )),
    }
}

/// The touch an `action` record holds: Its gesture, where the finger went
/// down, and for a drag where it came up and in how many motions.
fn touch_of(record: &Record) -> Result<Touch, String> {
    let from = point(record).ok_or("its touch has no position")?;
    match text(record, "gesture") {
        Some("tap") => Ok(Touch::Tap { at: from }),
        Some("drag") => Ok(Touch::Drag {
            from,
            to: Point {
                x: unsigned(record.field("to_x")).ok_or("its drag has no `to_x`")?,
                y: unsigned(record.field("to_y")).ok_or("its drag has no `to_y`")?,
            },
            motions: unsigned(record.field("motions"))
                .filter(|motions| (1..=vocabulary::MOST_DRAG_MOTIONS).contains(motions))
                .ok_or("its drag names no count of motions this build sends")?,
            // A capture from before the spacing could be said has none, and
            // was sent with what is still the spacing of a line without it.
            step_ms: match record.field("step_ms") {
                None => vocabulary::DRAG_STEP_MS,
                Some(given) => given
                    .as_u64()
                    .filter(|ms| (1..=vocabulary::MOST_DRAG_STEP_MS).contains(ms))
                    .ok_or("its drag names no spacing of motions this build sends")?,
            },
        }),
        Some(other) => Err(format!(
            "its touch is a `{other}`, which is no gesture of this build's vocabulary"
        )),
        None => Err("its touch names no gesture".to_owned()),
    }
}

/// The injection a capture recorded, to be sent again. A capture that holds
/// no injection, or more than one action, is refused with the reason.
pub(crate) fn recorded(capture: &Capture) -> Result<Injection, String> {
    let actions: Vec<&Record> = capture
        .records
        .iter()
        .filter(|r| r.mechanism_id.starts_with(MECHANISM_PREFIX) && r.member == "action")
        .collect();
    let [record] = actions[..] else {
        return Err(if actions.is_empty() {
            "it holds no injection. A replay takes the capture `dsido <route> inject --out` \
             writes"
                .to_owned()
        } else {
            format!("it holds {} actions, and a replay sends one", actions.len())
        });
    };
    let extent = Extent {
        width: unsigned(record.payload.at(&["extent", "width"]))
            .ok_or("its action record has no extent")?,
        height: unsigned(record.payload.at(&["extent", "height"]))
            .ok_or("its action record has no extent")?,
    };
    let action = action_of(record)?;
    // A text that was typed on a named layout is typed on it again.
    let layout = record
        .field("layout")
        .and_then(Native::as_str)
        .map(super::vocabulary::layout_named)
        .transpose()?;
    Ok(
        Injection::on_layout(action, extent, layout).replaying(ReplaySource {
            route: record.mechanism_id.to_string(),
            tool_version: capture.tool_version.clone(),
            closed: capture.timestamp.clone(),
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{self, CAPTURE_SCHEMA_VERSION};
    use crate::drive::injection::{self, Route};
    use crate::drive::vocabulary::{ActionArgs, ActionKind};
    use crate::timing::{ClockIdentity, MeasuredDuration, Stamp};

    /// A route of the tests' own, so that they run whichever routes the build
    /// has.
    const WLR: Route = Route {
        mechanism_id: "inject-wlr",
        finding_prefix: "input.inject_wlr",
        transport: "wayland",
        gates: crate::capture::Gates {
            permission_dialog: false,
            needs_privilege: false,
            side_effects: true,
        },
    };

    /// A capture that holds what `dsido wlr inject` records for a line.
    fn captured(line: &ActionArgs) -> Capture {
        let (action, extent) = vocabulary::parse(line).unwrap();
        let injection = Injection::of(action, extent);
        Capture {
            schema_version: CAPTURE_SCHEMA_VERSION.to_owned(),
            tool: "dsido".to_owned(),
            tool_version: "0.0.9".to_owned(),
            timestamp: Some("2026-11-20T10:00:00+00:00".to_owned()),
            host: None,
            clock: ClockIdentity {
                machine_id: None,
                boot_id: None,
                instrument_clock_id: None,
            },
            window: MeasuredDuration::between(
                Stamp::instrument_now("capture_start"),
                Stamp::instrument_now("capture_end"),
            ),
            instrument: None,
            environment: None,
            dissectors: Vec::new(),
            records: vec![injection::action_record(&WLR, &injection, 1_000)],
            stream: None,
        }
    }

    const EXTENT_720: Extent = Extent {
        width: 1280,
        height: 720,
    };

    fn line(action: ActionKind, value: Option<&str>) -> ActionArgs {
        ActionArgs {
            action,
            value: value.map(str::to_owned),
            at: None,
            by: None,
            button: ButtonChoice::Left,
            extent: "1280,720".to_owned(),
            to: None,
            steps: None,
            step_ms: None,
            wait_witness: None,
        }
    }

    fn lines() -> Vec<ActionArgs> {
        vec![
            line(ActionKind::Key, Some("enter")),
            line(ActionKind::Key, Some("?")),
            line(ActionKind::Text, Some("Hello, world")),
            ActionArgs {
                at: Some("640,400".to_owned()),
                button: ButtonChoice::Right,
                ..line(ActionKind::Click, None)
            },
            line(ActionKind::Click, None),
            ActionArgs {
                at: Some("10,20".to_owned()),
                ..line(ActionKind::Move, None)
            },
            ActionArgs {
                by: Some("40,-10".to_owned()),
                ..line(ActionKind::Move, None)
            },
            ActionArgs {
                by: Some("0,-3".to_owned()),
                ..line(ActionKind::Scroll, None)
            },
            ActionArgs {
                at: Some("640,400".to_owned()),
                ..line(ActionKind::Touch, Some("tap"))
            },
            ActionArgs {
                at: Some("100,200".to_owned()),
                to: Some("500,100".to_owned()),
                steps: Some(4),
                ..line(ActionKind::Touch, Some("drag"))
            },
            ActionArgs {
                at: Some("100,200".to_owned()),
                to: Some("500,100".to_owned()),
                step_ms: Some(40),
                ..line(ActionKind::Touch, Some("drag"))
            },
        ]
    }

    #[test]
    fn every_kind_of_action_reads_back_as_the_action_that_was_recorded() {
        for line in lines() {
            let (action, extent) = vocabulary::parse(&line).unwrap();
            let original = Injection::of(action, extent);
            let capture = captured(&line);
            // Through the file form too, which is what a replay reads.
            let text = serde_json::to_string(&capture).unwrap();
            let read = capture::parse(&text, "test").unwrap();
            let replayed = recorded(&read).unwrap_or_else(|why| panic!("{line:?}: {why}"));
            assert_eq!(replayed.action, original.action, "{line:?}");
            assert_eq!(replayed.extent, original.extent, "{line:?}");
            // The same action is the same steps, which is the whole of a
            // deterministic stimulus.
            assert_eq!(replayed.plan.steps, original.plan.steps, "{line:?}");
            let source = replayed.replay_of.unwrap();
            assert_eq!(source.route, "inject-wlr");
            assert_eq!(source.tool_version, "0.0.9");
        }
    }

    #[test]
    fn a_text_typed_on_a_named_layout_is_replayed_on_that_layout() {
        use crate::drive::layout_tables::DE;

        let mut capture = captured(&line(ActionKind::Text, Some("zy")));
        let typed = Injection::on_layout(Action::Text("zy".to_owned()), EXTENT_720, Some(&DE));
        capture.records = vec![injection::action_record(&WLR, &typed, 1_000)];
        let replayed = recorded(&capture).unwrap();
        assert_eq!(replayed.layout, Some(&DE));
        assert_eq!(replayed.plan, typed.plan);
        // A layout this build has no table for is refused, and not typed on
        // another.
        let Native::Map(fields) = &mut capture.records[0].payload else {
            panic!("an action record is a map");
        };
        for (key, value) in fields.iter_mut() {
            if key == "layout" {
                *value = Native::Str("xx".to_owned());
            }
        }
        assert!(
            recorded(&capture)
                .unwrap_err()
                .contains("no table was generated")
        );
    }

    #[test]
    fn the_record_of_a_replay_says_what_it_replays() {
        let capture = captured(&line(ActionKind::Key, Some("a")));
        let replayed = recorded(&capture).unwrap();
        let record = injection::action_record(&WLR, &replayed, 2_000);
        assert_eq!(
            record
                .payload
                .at(&["replay_of", "route"])
                .and_then(Native::as_str),
            Some("inject-wlr")
        );
        assert_eq!(
            record
                .payload
                .at(&["replay_of", "tool_version"])
                .and_then(Native::as_str),
            Some("0.0.9")
        );
        // An action that is not a replay says nothing of one.
        let fresh = Injection::of(replayed.action.clone(), replayed.extent);
        assert!(
            injection::action_record(&WLR, &fresh, 3_000)
                .field("replay_of")
                .is_none()
        );
    }

    #[test]
    fn a_capture_that_is_no_injection_or_holds_what_cannot_be_sent_is_refused() {
        let mut none = captured(&line(ActionKind::Key, Some("a")));
        none.records.clear();
        assert!(recorded(&none).unwrap_err().contains("holds no injection"));

        let mut two = captured(&line(ActionKind::Key, Some("a")));
        two.records.push(two.records[0].clone());
        assert!(recorded(&two).unwrap_err().contains("holds 2 actions"));

        let mut foreign = captured(&line(ActionKind::Key, Some("a")));
        let Native::Map(fields) = &mut foreign.records[0].payload else {
            panic!("the action's payload is a map");
        };
        fields[0].1 = Native::Str("drag".to_owned());
        assert!(recorded(&foreign).unwrap_err().contains("`drag`"));

        // A watcher's capture holds records and no action of an injector.
        let watcher = capture::parse(
            include_str!("../../tests/fixtures/captures/gnome.json"),
            "g",
        )
        .unwrap();
        assert!(recorded(&watcher).is_err());
    }

    #[test]
    fn a_touch_that_is_not_a_gesture_of_this_build_is_refused_with_why() {
        let tap = ActionArgs {
            at: Some("640,400".to_owned()),
            ..line(ActionKind::Touch, Some("tap"))
        };
        let mut capture = captured(&tap);
        let Native::Map(fields) = &mut capture.records[0].payload else {
            panic!("an action record is a map");
        };
        for (key, value) in fields.iter_mut() {
            if key == "gesture" {
                *value = Native::Str("pinch".to_owned());
            }
        }
        let refused = recorded(&capture).unwrap_err();
        assert!(refused.contains("`pinch`"), "{refused}");
    }
}
