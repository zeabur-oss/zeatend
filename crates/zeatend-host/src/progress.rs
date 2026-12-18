//! The progress of an install, one JSON object per line.
//!
//! The install unit prints these lines on stdout, so the journal keeps them. The command that
//! follows the unit, and any screen that shows an install, reads them back with [`Event::parse`].

use serde::{Deserialize, Serialize};

/// One step of progress. On the wire it is a JSON object whose `event` field names the variant,
/// for example `{"event":"step","text":"Checking the host"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// A step starts.
    Step {
        /// What the step does.
        text: String,
    },
    /// A detail of the current step, such as a URL or a check result.
    Note {
        /// The detail.
        text: String,
    },
    /// Part of the result, such as the plan or what to run next. It can have more than one line.
    Line {
        /// The text.
        text: String,
    },
    /// How much of a download has arrived.
    Download {
        /// Bytes received.
        done: u64,
        /// The size, when the server sent it.
        total: Option<u64>,
        /// Bytes per second.
        rate: u64,
    },
    /// The current download ended.
    DownloadEnd,
    /// The install finished.
    Done,
    /// The install stopped with an error.
    Failed {
        /// The error.
        error: String,
        /// What went wrong, which sets the exit code of the command that follows the install.
        #[serde(default)]
        kind: Kind,
        /// Commands to run next. They hold no secret.
        #[serde(default)]
        next: Vec<String>,
    },
}

/// What went wrong, for the `kind` field of a failure and the exit code.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The command ran and failed.
    #[default]
    Failed,
    /// A flag or value is wrong.
    InvalidCommandLine,
    /// A download or a service on the network cannot be reached.
    Unreachable,
    /// The checks of `doctor` cannot run, such as without root.
    CannotCheck,
    /// A required value is missing, or a question has no terminal to ask on; the person has to
    /// decide.
    NeedsInput,
}

impl Kind {
    /// The process exit code.
    #[must_use]
    pub const fn exit_code(self) -> u8 {
        match self {
            Self::Failed | Self::InvalidCommandLine => 2,
            Self::Unreachable | Self::CannotCheck => 3,
            Self::NeedsInput => 4,
        }
    }
}

impl Event {
    /// The event as one line of JSON, without the line feed.
    #[must_use]
    pub fn to_line(&self) -> String {
        // Strings and integers always serialize.
        serde_json::to_string(self).unwrap_or_default()
    }

    /// The event in `line`, or `None` when `line` is not an event: another program's output, or
    /// an event from a later version of zeatend.
    #[must_use]
    pub fn parse(line: &str) -> Option<Self> {
        serde_json::from_str(line.trim_end()).ok()
    }

    /// Whether the install ends with this event.
    #[must_use]
    pub const fn is_last(&self) -> bool {
        matches!(self, Self::Done | Self::Failed { .. })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn each_event_is_one_json_line() {
        let cases = [
            (
                Event::Step {
                    text: "Checking the host".to_owned(),
                },
                json!({"event": "step", "text": "Checking the host"}),
            ),
            (
                Event::Note {
                    text: "ok   memory".to_owned(),
                },
                json!({"event": "note", "text": "ok   memory"}),
            ),
            (
                Event::Line {
                    text: "K3s v1.37.2+k3s1\n  on node-1".to_owned(),
                },
                json!({"event": "line", "text": "K3s v1.37.2+k3s1\n  on node-1"}),
            ),
            (
                Event::Download {
                    done: 1024,
                    total: Some(4096),
                    rate: 512,
                },
                json!({"event": "download", "done": 1024, "total": 4096, "rate": 512}),
            ),
            (
                Event::Download {
                    done: 1,
                    total: None,
                    rate: 0,
                },
                json!({"event": "download", "done": 1, "total": null, "rate": 0}),
            ),
            (Event::DownloadEnd, json!({"event": "download_end"})),
            (Event::Done, json!({"event": "done"})),
            (
                Event::Failed {
                    error: "the host is not ready".to_owned(),
                    kind: Kind::Unreachable,
                    next: vec!["zeatend doctor".to_owned()],
                },
                json!({
                    "event": "failed",
                    "error": "the host is not ready",
                    "kind": "unreachable",
                    "next": ["zeatend doctor"]
                }),
            ),
        ];
        for (event, expected) in cases {
            let line = event.to_line();
            assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), expected);
            assert!(!line.contains('\n'), "{line}");
            assert_eq!(Event::parse(&line), Some(event));
        }
    }

    #[test]
    fn a_failed_event_without_a_kind_is_a_plain_failure() {
        let line = json!({"event": "failed", "error": "no"}).to_string();
        assert_eq!(
            Event::parse(&line),
            Some(Event::Failed {
                error: "no".to_owned(),
                kind: Kind::Failed,
                next: Vec::new()
            })
        );
    }

    #[test]
    fn other_lines_are_not_events() {
        for line in [
            "",
            "thread 'main' panicked at src/main.rs:1:1",
            &json!({"event": "progress_bar", "value": 3}).to_string(),
            &json!({"text": "no tag"}).to_string(),
            &json!([1, 2, 3]).to_string(),
        ] {
            assert_eq!(Event::parse(line), None, "{line}");
        }
        let done = format!("{}\n", json!({"event": "done"}));
        assert_eq!(Event::parse(&done), Some(Event::Done));
    }

    #[test]
    fn only_done_and_failed_end_an_install() {
        assert!(Event::Done.is_last());
        assert!(
            Event::Failed {
                error: String::new(),
                kind: Kind::Failed,
                next: Vec::new()
            }
            .is_last()
        );
        assert!(!Event::DownloadEnd.is_last());
    }
}
