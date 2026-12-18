//! How a failed command is reported: one line of text, or one JSON object, and an exit code.

use std::process::ExitCode;

use serde::Serialize;
use zeatend_host::HostError;

use crate::{InstallError, OutputFormat, output};

/// What went wrong, for the `kind` field and the exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    /// The command ran and failed.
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
    pub(crate) const fn exit_code(self) -> u8 {
        match self {
            Self::Failed | Self::InvalidCommandLine => 2,
            Self::Unreachable | Self::CannotCheck => 3,
            Self::NeedsInput => 4,
        }
    }
}

/// A failed command. As JSON on stderr it is `{"kind", "detail", "next"}`; `next` never holds a
/// secret or a link.
#[derive(Debug, Serialize)]
pub(crate) struct Failure {
    /// What went wrong.
    pub kind: Kind,
    /// The message for the person or the agent.
    pub detail: String,
    /// Commands to run next.
    pub next: Vec<String>,
}

impl Failure {
    pub(crate) fn new(kind: Kind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
            next: Vec::new(),
        }
    }

    /// Adds a command to run next.
    pub(crate) fn then(mut self, command: &str) -> Self {
        self.next.push(command.to_owned());
        self
    }

    /// Writes the failure to stderr in `format`, and returns the exit code of its kind.
    pub(crate) fn report(&self, format: OutputFormat) -> ExitCode {
        match format {
            OutputFormat::Text => output::err(&format!("error: {}", self.detail)),
            OutputFormat::Json => match serde_json::to_string(self) {
                Ok(json) => output::err(&json),
                Err(error) => output::err(&format!("error: {error}")),
            },
        }
        ExitCode::from(self.kind.exit_code())
    }
}

impl From<&InstallError> for Failure {
    fn from(error: &InstallError) -> Self {
        use InstallError as E;
        let (kind, next): (Kind, &[&str]) = match error {
            E::Host(HostError::Download { .. }) => (Kind::Unreachable, &[]),
            E::NoTerminal => (Kind::NeedsInput, &["zeatend guide uninstall"]),
            E::NoToken => (Kind::NeedsInput, &["zeatend guide join"]),
            E::NoInternalIp(_) => (Kind::NeedsInput, &["zeatend guide add-node"]),
            E::NotPlan { .. } | E::Stale(_) => (Kind::Failed, &["zeatend plan --output json"]),
            E::Blocked(_) | E::HostNotReady => (Kind::Failed, &["zeatend doctor"]),
            E::Plan(_)
            | E::Host(_)
            | E::Detached(_)
            | E::UnitFailed(_)
            | E::UnitEnded(_)
            | E::StepOrder { .. }
            | E::NoInstallScript
            | E::SharedToken { .. }
            | E::NotText(_)
            | E::NotUtf8(_)
            | E::NotRecord(_)
            | E::Serialize { .. }
            | E::CurrentExe(_)
            | E::WorkingDir(_)
            | E::Terminal(_)
            | E::Stdin(_)
            | E::KubeSoloTakesNoNodes
            | E::NotAServer
            | E::K3sWithoutEtcd
            | E::K3sOwnNetwork
            | E::NoNodeName
            | E::NoKubeletNode
            | E::NoSuchNode(_)
            | E::ScreensNeedRoot(_)
            | E::ScreensNeedSystemd(_)
            | E::ScreensJoin { .. }
            | E::InstallRuns(_)
            | E::VolumesOnMount { .. }
            | E::NotConfirmed
            | E::ProcessesRemain(_)
            | E::StashExists { .. }
            | E::Stash { .. }
            | E::Restore { .. } => (Kind::Failed, &[]),
        };
        let mut failure = Self::new(kind, error.to_string());
        failure.next = next.iter().map(|command| (*command).to_owned()).collect();
        failure
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_follow_the_shared_table() {
        assert_eq!(Kind::Failed.exit_code(), 2);
        assert_eq!(Kind::InvalidCommandLine.exit_code(), 2);
        assert_eq!(Kind::Unreachable.exit_code(), 3);
        assert_eq!(Kind::CannotCheck.exit_code(), 3);
        assert_eq!(Kind::NeedsInput.exit_code(), 4);
    }

    #[test]
    fn a_failure_is_one_object_with_kind_detail_and_next() {
        let failure =
            Failure::new(Kind::NeedsInput, "missing --address").then("zeatend guide add-node");
        assert_eq!(
            serde_json::to_string(&failure).unwrap(),
            r#"{"kind":"needs_input","detail":"missing --address","next":["zeatend guide add-node"]}"#
        );
    }

    #[test]
    fn install_errors_map_to_a_kind() {
        let kind = |error: InstallError| Failure::from(&error).kind;
        assert_eq!(
            kind(InstallError::Host(HostError::Download {
                url: "https://example.com".into(),
                reason: "timed out".into()
            })),
            Kind::Unreachable
        );
        assert_eq!(kind(InstallError::NoTerminal), Kind::NeedsInput);
        assert_eq!(kind(InstallError::NoToken), Kind::NeedsInput);
        assert_eq!(kind(InstallError::NotConfirmed), Kind::Failed);
        assert_eq!(kind(InstallError::HostNotReady), Kind::Failed);
        assert_eq!(kind(InstallError::Host(HostError::Random)), Kind::Failed);
    }

    #[test]
    fn next_names_commands_and_no_secret() {
        let failure = Failure::from(&InstallError::NoTerminal);
        assert_eq!(failure.next, ["zeatend guide uninstall"]);
        let shared = Failure::from(&InstallError::SharedToken {
            path: "/etc/zeatend.yaml".into(),
            mode: 0o644,
        });
        assert_eq!(shared.next, Vec::<String>::new());
    }
}
