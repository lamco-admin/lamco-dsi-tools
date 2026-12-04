//! What `dsido` and its uinput helper say to each other.
//!
//! `dsido` writes one request, as one line of JSON, to the helper's standard
//! input. The helper writes one report a line to its standard output: Who it
//! runs as and what the uinput node is, the device it created, each step as
//! it wrote it, and how it ended. Its exit code says the same as its last
//! report, so a caller that reads only one of the two is not misled.
//!
//! The helper may run with more rights than the user has, so the request is
//! bounded here and checked before the device is opened: It holds steps of
//! the shared vocabulary and nothing else, and no path, no command and no
//! name is taken from it.

use serde::{Deserialize, Serialize};

use super::vocabulary::{Extent, Step};

/// The name of this exchange. A helper that is handed another refuses it.
/// The second version came with touch: Its steps may be a finger going down,
/// moving and coming up, for which the helper makes a multitouch device. The
/// third came with the time the device is kept after the last step, the axes
/// the device was made with, and the times of its first and last event. The
/// fourth came with the settle's own report and the go-ahead: A helper asked
/// for it waits after the settle until `dsido` has made sure the compositor
/// can deliver the first step.
pub(crate) const PROTOCOL: &str = "dsido-uinput-v4";

/// The exchanges of earlier builds, which this helper refuses by name, each
/// with what it is from before: A `dsido` and a helper of two builds are not
/// run together.
pub(crate) const PROTOCOL_BEFORE_TOUCH: &str = "dsido-uinput-v1";
pub(crate) const PROTOCOL_BEFORE_SETTLE_AFTER: &str = "dsido-uinput-v2";
pub(crate) const PROTOCOL_BEFORE_GO_AHEAD: &str = "dsido-uinput-v3";
const EARLIER: [(&str, &str); 3] = [
    (PROTOCOL_BEFORE_TOUCH, "before touch"),
    (
        PROTOCOL_BEFORE_SETTLE_AFTER,
        "before the device's last events were given time",
    ),
    (
        PROTOCOL_BEFORE_GO_AHEAD,
        "before the first step could wait for the compositor",
    ),
];

/// The line `dsido` writes to a helper asked for the go-ahead, once the
/// compositor can deliver the first step. Anything else, or the end of the
/// input, calls the steps off.
pub(crate) const GO_AHEAD: &str = "go";

/// The node the helper opens. It is not configurable.
pub(crate) const UINPUT_NODE: &str = "/dev/uinput";

/// The name the device has in the kernel's list of input devices.
pub(crate) const DEVICE_NAME: &str = "dsido virtual input";

pub(crate) const EXIT_FAILED: i32 = 1;
pub(crate) const EXIT_USAGE: i32 = 2;
pub(crate) const EXIT_REFUSED: i32 = 3;
pub(crate) const EXIT_NOT_AVAILABLE: i32 = 4;

/// The longest a request may be, in bytes, its line ending included. The
/// helper reads no more than this before it parses anything, so a request
/// cannot make it hold more than this in memory. A request of `MAX_STEPS`
/// steps is well under it.
pub(crate) const MAX_REQUEST_BYTES: usize = 1_048_576;
/// The most steps one request may hold.
pub(crate) const MAX_STEPS: usize = 4096;
/// The longest one pause may be, in milliseconds.
pub(crate) const MAX_PAUSE_MS: u64 = 1_000;
/// The longest the new device may be given before the first step.
pub(crate) const MAX_SETTLE_MS: u64 = 5_000;
/// The longest the device may be kept after the last step.
pub(crate) const MAX_SETTLE_AFTER_MS: u64 = 5_000;
/// `KEY_MAX`: The highest code the kernel takes for a key or a button.
pub(crate) const MAX_KEY_CODE: u32 = 0x2ff;
/// The farthest one relative motion or one scroll may go.
pub(crate) const MAX_RELATIVE: u32 = 10_000;
/// The largest extent an absolute position may be in, each way.
pub(crate) const MAX_EXTENT: u32 = 65_535;
/// The highest number a touch point may have, which is also the last of
/// the ten slots the helper's multitouch device has.
pub(crate) const MAX_TOUCH_ID: u32 = 9;

/// What `dsido` asks the helper for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub protocol: String,
    pub steps: Vec<Step>,
    pub extent: Extent,
    /// How long the new device is given before the first step, in
    /// milliseconds. A desktop reads a new device only once udev has
    /// announced it.
    pub settle_ms: u64,
    /// How long the device is kept after the last step, in milliseconds, so
    /// that a reader has taken the last events before the device goes away.
    /// A request of an earlier exchange has none, and is refused by its
    /// name before this is looked at.
    #[serde(default)]
    pub settle_after_ms: u64,
    /// Whether the helper waits after the settle for the line [`GO_AHEAD`]
    /// on its standard input before the first step. `dsido` asks for it when
    /// it waits for a witness's seat to have touch, which it can see and the
    /// helper cannot.
    #[serde(default)]
    pub go_ahead: bool,
}

/// One absolute axis as the device was made with it: What a reader of the
/// device is told of the axis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Axis {
    /// The kernel's name of the axis, as `ABS_MT_POSITION_X`.
    pub name: String,
    pub minimum: i32,
    pub maximum: i32,
    /// Units a millimeter, as the kernel defines an axis's resolution. Zero
    /// says the axis has none.
    pub resolution: i32,
}

/// The device the helper made, as its report says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct MadeDevice {
    pub name: String,
    /// Where the kernel put the device, when that could be read.
    pub syspath: Option<String>,
    pub devnode: Option<String>,
    pub capabilities: Vec<String>,
    /// The absolute axes the device was made with, each with its range
    /// and resolution.
    #[serde(default)]
    pub axes: Vec<Axis>,
    pub requested_ns: u64,
    pub created_ns: u64,
}

/// One line of what the helper says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(crate) enum Report {
    /// Who the helper runs as, and what the uinput node is. Written first,
    /// before anything is decided from it.
    Privilege {
        real_uid: u32,
        effective_uid: u32,
        real_gid: u32,
        effective_gid: u32,
        node: String,
        node_present: bool,
        /// The node's permission bits, owner and group, when it is there.
        node_mode: Option<u32>,
        node_uid: Option<u32>,
        node_gid: Option<u32>,
    },
    /// The device the helper made. Its members are a line of their own type
    /// so that a report stays small to hand back as an error.
    DeviceCreated(Box<MadeDevice>),
    /// The settle before the first step is over: When it began and ended.
    /// A helper asked for the go-ahead waits for it from here.
    Settled {
        settle_ms: u64,
        started_ns: u64,
        ended_ns: u64,
    },
    /// One step, written to the device and followed by the kernel's
    /// `SYN_REPORT`. Both times are the helper's readings of the clock
    /// `dsido` reads too.
    Step {
        seq: u64,
        step: Step,
        requested_ns: u64,
        written_ns: u64,
    },
    /// The device is gone. With it, when the first and the last frame of
    /// events had been written, when the device was let go and how many
    /// frames it was written, so that a capture shows how long a reader had
    /// before the first event and after the last.
    DeviceDestroyed {
        at_ns: u64,
        #[serde(default)]
        first_event_ns: Option<u64>,
        #[serde(default)]
        last_event_ns: Option<u64>,
        #[serde(default)]
        destroy_requested_ns: Option<u64>,
        #[serde(default)]
        frames_written: u64,
    },
    /// The helper may not do this as the user it runs as.
    Refused {
        message: String,
    },
    /// The kernel offers no uinput here.
    NotAvailable {
        message: String,
    },
    Failed {
        message: String,
    },
    /// The request was not one this helper takes.
    Usage {
        message: String,
    },
}

impl Report {
    /// The exit code a helper ends with after this report, when the report
    /// ends it.
    pub(crate) fn exit_code(&self) -> Option<i32> {
        match self {
            Self::Refused { .. } => Some(EXIT_REFUSED),
            Self::NotAvailable { .. } => Some(EXIT_NOT_AVAILABLE),
            Self::Failed { .. } => Some(EXIT_FAILED),
            Self::Usage { .. } => Some(EXIT_USAGE),
            _ => None,
        }
    }
}

fn within(what: &str, value: u32, limit: u32) -> Result<(), String> {
    if value > limit {
        return Err(format!("{what} {value} is above the limit of {limit}"));
    }
    Ok(())
}

/// Whether a request is one the helper takes. Everything in it is bounded,
/// because the helper may hold rights the writer of the request does not.
pub(crate) fn validate(request: &Request) -> Result<(), String> {
    if let Some((earlier, from)) = EARLIER
        .iter()
        .find(|(earlier, _)| request.protocol == *earlier)
    {
        return Err(format!(
            "the request names protocol `{earlier}`, the exchange of a dsido from {from}, and \
             this helper speaks `{PROTOCOL}`: Start the helper that was built with the dsido \
             that starts it"
        ));
    }
    if request.protocol != PROTOCOL {
        return Err(format!(
            "the request names protocol `{}`, and this helper speaks `{PROTOCOL}`",
            request.protocol
        ));
    }
    if request.steps.len() > MAX_STEPS {
        return Err(format!(
            "the request holds {} steps, and the limit is {MAX_STEPS}",
            request.steps.len()
        ));
    }
    if request.settle_ms > MAX_SETTLE_MS {
        return Err(format!(
            "a settle time of {} ms is above the limit of {MAX_SETTLE_MS}",
            request.settle_ms
        ));
    }
    if request.settle_after_ms > MAX_SETTLE_AFTER_MS {
        return Err(format!(
            "a settle time after the last step of {} ms is above the limit of \
             {MAX_SETTLE_AFTER_MS}",
            request.settle_after_ms
        ));
    }
    let Extent { width, height } = request.extent;
    if width == 0 || height == 0 {
        return Err("the extent has no width or no height".to_owned());
    }
    within("an extent of", width.max(height), MAX_EXTENT)?;
    // The touch points that are down, so that a motion or a lift names one
    // that is, and no point goes down twice.
    let mut down = std::collections::BTreeSet::new();
    for step in &request.steps {
        match *step {
            Step::TouchDown { id, x, y } | Step::TouchMotion { id, x, y } => {
                within("a touch point numbered", id, MAX_TOUCH_ID)?;
                // An axis from 0 to 0 has no range, and a reader of input
                // devices drops a device with such a position axis.
                if width < 2 || height < 2 {
                    return Err(format!(
                        "a touch needs an extent of at least 2 each way, and it is \
                         {width},{height}: A position axis whose lowest and highest value are \
                         one has no range"
                    ));
                }
                if x >= width || y >= height {
                    return Err(format!("the touch position {x},{y} is outside the extent"));
                }
                let goes_down = matches!(step, Step::TouchDown { .. });
                if goes_down && !down.insert(id) {
                    return Err(format!("touch point {id} goes down while it is down"));
                }
                if !goes_down && !down.contains(&id) {
                    return Err(format!("touch point {id} moves while it is not down"));
                }
            }
            Step::TouchUp { id } => {
                within("a touch point numbered", id, MAX_TOUCH_ID)?;
                if !down.remove(&id) {
                    return Err(format!("touch point {id} comes up while it is not down"));
                }
            }
            Step::Key { code, .. } | Step::Button { code, .. } => {
                within("key or button code", code, MAX_KEY_CODE)?;
            }
            Step::MotionAbsolute { x, y } => {
                if x >= width || y >= height {
                    return Err(format!("the position {x},{y} is outside the extent"));
                }
            }
            Step::Motion { dx, dy } => {
                within(
                    "a relative motion of",
                    dx.unsigned_abs().max(dy.unsigned_abs()),
                    MAX_RELATIVE,
                )?;
            }
            Step::Scroll { notches, .. } => {
                within("a scroll of", notches.unsigned_abs(), MAX_RELATIVE)?;
            }
            Step::Pause { ms } => {
                if ms > MAX_PAUSE_MS {
                    return Err(format!(
                        "a pause of {ms} ms is above the limit of {MAX_PAUSE_MS}"
                    ));
                }
            }
            Step::Modifiers { .. } => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(steps: Vec<Step>) -> Request {
        Request {
            protocol: PROTOCOL.to_owned(),
            steps,
            extent: Extent {
                width: 1920,
                height: 1080,
            },
            settle_ms: 500,
            settle_after_ms: 250,
            go_ahead: false,
        }
    }

    #[test]
    fn a_request_of_the_shared_vocabulary_is_taken() {
        let asked = request(vec![
            Step::Key {
                code: 30,
                pressed: true,
            },
            Step::Pause { ms: 30 },
            Step::MotionAbsolute { x: 1919, y: 0 },
            Step::Scroll {
                horizontal: false,
                notches: -3,
            },
        ]);
        assert_eq!(validate(&asked), Ok(()));
        // And it is one line of JSON both ways.
        let line = serde_json::to_string(&asked).unwrap();
        assert!(!line.contains('\n'));
        assert_eq!(serde_json::from_str::<Request>(&line).unwrap(), asked);
    }

    #[test]
    fn everything_in_a_request_is_bounded() {
        let refuses = |steps: Vec<Step>| validate(&request(steps)).is_err();
        assert!(refuses(vec![Step::Key {
            code: 0x300,
            pressed: true
        }]));
        assert!(refuses(vec![Step::Button {
            code: 70_000,
            pressed: true
        }]));
        assert!(refuses(vec![Step::MotionAbsolute { x: 1920, y: 0 }]));
        assert!(refuses(vec![Step::Motion {
            dx: i32::MIN,
            dy: 0
        }]));
        assert!(refuses(vec![Step::Scroll {
            horizontal: true,
            notches: 10_001
        }]));
        assert!(refuses(vec![Step::Pause { ms: 1_001 }]));
        assert!(refuses(vec![Step::Pause { ms: 1 }; MAX_STEPS + 1]));

        let mut slow = request(Vec::new());
        slow.settle_ms = MAX_SETTLE_MS + 1;
        assert!(validate(&slow).is_err());
        let mut other = request(Vec::new());
        other.protocol = "dsido-uinput-v0".to_owned();
        assert!(validate(&other).unwrap_err().contains("dsido-uinput-v4"));
        let mut kept = request(Vec::new());
        kept.settle_after_ms = MAX_SETTLE_AFTER_MS + 1;
        assert!(validate(&kept).unwrap_err().contains("after the last step"));
        let mut flat = request(Vec::new());
        flat.extent.height = 0;
        assert!(validate(&flat).is_err());
    }

    #[test]
    fn the_exchange_of_the_builds_before_touch_is_refused_by_its_name() {
        assert_eq!(PROTOCOL, "dsido-uinput-v4");
        // A request of the old exchange that is otherwise well formed.
        let old = r#"{"protocol":"dsido-uinput-v1","steps":[{"key":{"code":30,"pressed":true}}],
                      "extent":{"width":1920,"height":1080},"settle_ms":500}"#;
        let request: Request = serde_json::from_str(old).unwrap();
        let refused = validate(&request).unwrap_err();
        assert!(refused.contains("dsido-uinput-v1"), "{refused}");
        assert!(refused.contains("before touch"), "{refused}");
        assert!(refused.contains("dsido-uinput-v4"), "{refused}");
        // The exchange of the builds with touch and no settle after the last
        // step has no such member, and is refused by its name all the same.
        let second = r#"{"protocol":"dsido-uinput-v2","steps":[{"touch_up":{"id":0}}],
                         "extent":{"width":1920,"height":1080},"settle_ms":500}"#;
        let second: Request = serde_json::from_str(second).unwrap();
        let refused_second = validate(&second).unwrap_err();
        assert!(
            refused_second.contains("dsido-uinput-v2")
                && refused_second.contains("were given time"),
            "{refused_second}"
        );
        // The exchange of the builds whose helper went from the settle to the
        // first step without a go-ahead.
        let third = r#"{"protocol":"dsido-uinput-v3","steps":[],
                        "extent":{"width":1920,"height":1080},"settle_ms":500,
                        "settle_after_ms":250}"#;
        let third: Request = serde_json::from_str(third).unwrap();
        assert!(!third.go_ahead);
        let refused_third = validate(&third).unwrap_err();
        assert!(
            refused_third.contains("dsido-uinput-v3")
                && refused_third.contains("wait for the compositor"),
            "{refused_third}"
        );
        // The same steps under this exchange's name are taken.
        let now = Request {
            protocol: PROTOCOL.to_owned(),
            ..request
        };
        assert_eq!(validate(&now), Ok(()));
    }

    #[test]
    fn a_touch_is_one_line_of_the_request_and_is_bounded_like_every_step() {
        let tap = vec![
            Step::TouchDown {
                id: 0,
                x: 640,
                y: 400,
            },
            Step::Pause { ms: 30 },
            Step::TouchMotion {
                id: 0,
                x: 700,
                y: 400,
            },
            Step::TouchUp { id: 0 },
        ];
        let asked = request(tap);
        assert_eq!(validate(&asked), Ok(()));
        let line = serde_json::to_string(&asked).unwrap();
        assert!(
            line.contains(r#"{"touch_down":{"id":0,"x":640,"y":400}}"#),
            "{line}"
        );
        assert!(line.contains(r#"{"touch_up":{"id":0}}"#), "{line}");
        assert_eq!(serde_json::from_str::<Request>(&line).unwrap(), asked);

        let refused = |steps: Vec<Step>| validate(&request(steps)).unwrap_err();
        // An extent with no range one way makes a position axis from 0 to 0.
        let mut thin = request(vec![
            Step::TouchDown { id: 0, x: 0, y: 5 },
            Step::TouchUp { id: 0 },
        ]);
        thin.extent.width = 1;
        assert!(validate(&thin).unwrap_err().contains("has no range"));
        // A position outside the extent, and a point past the device's slots.
        assert!(
            refused(vec![Step::TouchDown {
                id: 0,
                x: 1920,
                y: 0
            }])
            .contains("outside")
        );
        assert!(
            refused(vec![Step::TouchDown {
                id: MAX_TOUCH_ID + 1,
                x: 1,
                y: 1
            }])
            .contains("above the limit")
        );
        // A point moves and comes up only while it is down, and goes down
        // only while it is not.
        assert!(refused(vec![Step::TouchMotion { id: 0, x: 1, y: 1 }]).contains("not down"));
        assert!(refused(vec![Step::TouchUp { id: 0 }]).contains("not down"));
        assert!(
            refused(vec![
                Step::TouchDown { id: 0, x: 1, y: 1 },
                Step::TouchDown { id: 0, x: 2, y: 2 },
            ])
            .contains("while it is down")
        );
        // Two points may be down at once: The device has a slot for each.
        assert_eq!(
            validate(&request(vec![
                Step::TouchDown { id: 0, x: 1, y: 1 },
                Step::TouchDown { id: 1, x: 2, y: 2 },
                Step::TouchUp { id: 0 },
                Step::TouchUp { id: 1 },
            ])),
            Ok(())
        );
    }

    #[test]
    fn the_device_report_is_one_flat_line_with_its_axes() {
        let made = Report::DeviceCreated(Box::new(MadeDevice {
            name: DEVICE_NAME.to_owned(),
            syspath: None,
            devnode: Some("/dev/input/event19".to_owned()),
            capabilities: vec!["keys 1 to 248".to_owned()],
            axes: vec![Axis {
                name: "ABS_MT_POSITION_X".to_owned(),
                minimum: 0,
                maximum: 1919,
                resolution: 4,
            }],
            requested_ns: 1,
            created_ns: 2,
        }));
        let line = serde_json::to_string(&made).unwrap();
        assert!(
            line.starts_with(r#"{"event":"device_created","name":"dsido virtual input","#),
            "{line}"
        );
        assert!(
            line.contains(
                r#""axes":[{"name":"ABS_MT_POSITION_X","minimum":0,"maximum":1919,"resolution":4}]"#
            ),
            "{line}"
        );
        assert_eq!(serde_json::from_str::<Report>(&line).unwrap(), made);
        // A line with no axes, as a helper wrote before it listed them, is
        // read with none.
        let before = r#"{"event":"device_created","name":"n","syspath":null,"devnode":null,
                         "capabilities":[],"requested_ns":1,"created_ns":2}"#;
        let Report::DeviceCreated(read) = serde_json::from_str::<Report>(before).unwrap() else {
            panic!("the device report");
        };
        assert_eq!(read.axes, []);
    }

    #[test]
    fn a_request_with_a_field_the_helper_does_not_know_is_not_read() {
        let extra = r#"{"protocol":"dsido-uinput-v1","steps":[],"extent":{"width":1,"height":1},
                        "settle_ms":0,"node":"/dev/other"}"#;
        assert!(serde_json::from_str::<Request>(extra).is_err());
    }

    #[test]
    fn a_report_that_ends_the_helper_has_an_exit_code_of_its_own() {
        let message = String::new;
        assert_eq!(
            Report::Refused { message: message() }.exit_code(),
            Some(EXIT_REFUSED)
        );
        assert_eq!(
            Report::NotAvailable { message: message() }.exit_code(),
            Some(EXIT_NOT_AVAILABLE)
        );
        assert_eq!(
            Report::Failed { message: message() }.exit_code(),
            Some(EXIT_FAILED)
        );
        assert_eq!(
            Report::Usage { message: message() }.exit_code(),
            Some(EXIT_USAGE)
        );
        let gone = Report::DeviceDestroyed {
            at_ns: 9,
            first_event_ns: Some(3),
            last_event_ns: Some(5),
            destroy_requested_ns: Some(8),
            frames_written: 2,
        };
        assert_eq!(gone.exit_code(), None);
        let line = serde_json::to_string(&gone).unwrap();
        assert_eq!(
            line,
            r#"{"event":"device_destroyed","at_ns":9,"first_event_ns":3,"last_event_ns":5,"destroy_requested_ns":8,"frames_written":2}"#
        );
        assert_eq!(serde_json::from_str::<Report>(&line).unwrap(), gone);
    }

    #[test]
    fn the_settle_is_a_report_of_its_own_and_the_go_ahead_a_member_of_the_request() {
        let settled = Report::Settled {
            settle_ms: 2_000,
            started_ns: 100,
            ended_ns: 2_000_100,
        };
        assert_eq!(settled.exit_code(), None);
        let line = serde_json::to_string(&settled).unwrap();
        assert_eq!(
            line,
            r#"{"event":"settled","settle_ms":2000,"started_ns":100,"ended_ns":2000100}"#
        );
        assert_eq!(serde_json::from_str::<Report>(&line).unwrap(), settled);

        let mut asked = request(vec![Step::Pause { ms: 1 }]);
        asked.go_ahead = true;
        let line = serde_json::to_string(&asked).unwrap();
        assert!(line.contains(r#""go_ahead":true"#), "{line}");
        assert_eq!(serde_json::from_str::<Request>(&line).unwrap(), asked);
        assert_eq!(validate(&asked), Ok(()));
    }
}
