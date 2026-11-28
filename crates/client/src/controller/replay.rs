//! A recorded session, and its replay. The desktop writes one JSON line per record when `PG_RECORD` names a
//! file: first `Init` (the start the controller was made from), then one `Update` per event, with the time it was
//! applied at and the commands it gave. `replay` starts a controller from `Init`, applies
//! each `Update`'s event at its time, and checks that the commands are the recorded ones. Time is an input, so nothing
//! here reads a clock.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use pg_model::versions::REPLAY_FORMAT_VERSION;
use serde::{Deserialize, Serialize};

use super::{Command, Controller, Event, Start};

// The recording's format is `pg_model::versions::REPLAY_FORMAT_VERSION`: bumped whenever a record's shape changes, so a
// file of another format is refused with its version (`parse`), not with a parse error. A file with no `format` on its
// `Init` is refused too.

/// One line of a recording.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Record {
    /// The controller's start: the format it is written in, and the start it was made from. The window's scale comes as
    /// the first size event, as it does live.
    Init {
        /// The format the recording is written in.
        format: i64,
        /// The start the recording was made from (boxed: it is much larger than the update's fields, and every record
        /// is as large as its largest variant).
        start: Box<Start>,
    },
    /// An event, applied at `now_ms`, and the commands it gave.
    Update {
        /// The time the event was applied at, in milliseconds.
        now_ms: u64,
        /// The event applied.
        event: Event,
        /// The commands the event gave.
        commands: Vec<Command>,
    },
}

/// A record for the controller's start, as `Controller::new` takes it.
pub fn init(controller: &Controller) -> Record {
    Record::Init { format: REPLAY_FORMAT_VERSION, start: Box::new(controller.initial().clone()) }
}

/// The records of a recording's text, one per line. A recording of another format is refused by its version, before its
/// records are read as this format's.
pub fn parse(text: &str) -> Result<Vec<Record>, String> {
    /// The part of a line that tells its format: an `Init` with no `format` is refused, not read as some format.
    #[derive(Deserialize)]
    struct Head {
        kind: String,
        #[serde(default)]
        format: Option<i64>,
    }
    let mut records = Vec::new();
    for (n, line) in text.lines().enumerate().filter(|(_, line)| !line.trim().is_empty()) {
        let head: Head = serde_json::from_str(line).map_err(|e| format!("line {}: {e}", n + 1))?;
        if head.kind == "Init" {
            let Some(format) = head.format else {
                return Err(format!(
                    "line {}: the Init has no format; this build reads format {REPLAY_FORMAT_VERSION}",
                    n + 1
                ));
            };
            if format != REPLAY_FORMAT_VERSION {
                return Err(format_refused(n + 1, format));
            }
        }
        records.push(serde_json::from_str(line).map_err(|e| format!("line {}: {e}", n + 1))?);
    }
    Ok(records)
}

/// The refusal of a recording made by another format, at `line` (the line of its Init).
fn format_refused(line: usize, format: impl core::fmt::Display) -> String {
    format!("line {line}: recorded by format {format}, this build reads {REPLAY_FORMAT_VERSION}")
}

/// Replay a recording: the number of events checked, or the first record whose commands differ from the recorded ones.
pub fn replay(records: &[Record]) -> Result<usize, String> {
    let Some((first, rest)) = records.split_first() else {
        return Err("an empty recording".to_string());
    };
    let Record::Init { format, start } = first else {
        return Err("a recording starts with its Init record".to_string());
    };
    if *format != REPLAY_FORMAT_VERSION {
        return Err(format_refused(1, format));
    }
    let mut controller = Controller::new((**start).clone());
    for (n, record) in rest.iter().enumerate() {
        // `rest` starts at the second record, which is the second line of the recording: its line is `n + 2`.
        let Record::Update { now_ms, event, commands } = record else {
            return Err(format!("line {}: a second Init", n + 2));
        };
        let got = controller.update(*now_ms, event.clone());
        if &got != commands {
            return Err(format!("line {}: the commands {got:?}, recorded {commands:?}", n + 2));
        }
    }
    Ok(rest.len())
}
