//! Interpretations that read records.
//!
//! Nothing here touches the system and nothing here is an observation. A lens
//! takes records a dissector produced and says something about them: which
//! protocol a global belongs to, how a set of intervals is distributed, what a
//! built-in table assumes. Each output names its basis, so a reader can tell
//! an opinion from the records under it.

//!
//! Every lens is in every build, whatever features it was compiled with: a
//! capture taken by a full build has to be readable by any `dsitell`. No lens
//! names a dissector or a transport. What ties a lens to a dissector is the
//! capture format: the member names and fields in
//! `docs/reference/capture-format.md`.

pub(crate) mod audio;
pub(crate) mod audio_loop;
pub(crate) mod cast_cursor;
pub(crate) mod cast_timing;
pub(crate) mod clipboard;
pub(crate) mod closed_loop;
pub(crate) mod compare;
pub(crate) mod cycle_timing;
pub(crate) mod desktop;
pub(crate) mod eis_assumption;
pub(crate) mod eis_lifecycle;
pub(crate) mod findings;
pub(crate) mod frame_timing;
pub(crate) mod glass;
pub(crate) mod health;
pub(crate) mod injection;
pub(crate) mod intervals;
pub(crate) mod machine_cost;
pub(crate) mod matrix;
pub(crate) mod outputs;
pub(crate) mod protocol_classes;
pub(crate) mod remote_desktop_interface;
pub(crate) mod replay;
pub(crate) mod restore_token;
pub(crate) mod session_state;
pub(crate) mod soak;
pub(crate) mod timing_report;
pub(crate) mod virtual_monitor;
