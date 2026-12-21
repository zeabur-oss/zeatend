//! How a failed command is reported: one line of text, or one JSON object, and an exit code.

use std::process::ExitCode;

use serde::Serialize;
use zeatend_host::HostError;
pub(crate) use zeatend_host::progress::Kind;
use zeatend_plan::PlanError;

use crate::{InstallError, OutputFormat, docs, output};

/// A failed command. As JSON on stderr it is `{"kind", "detail", "next"}`; `next` never holds a
/// secret.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Failure {
    /// What went wrong.
    pub kind: Kind,
    /// The message for the person or the agent.
    pub detail: String,
    /// Commands to run next, or the address of the docs page that covers the problem.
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

    /// Adds a command to run next, or a docs page to read.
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
            E::LegacyConfig(..) => (Kind::NeedsInput, &[docs::INSTALL_WITH_COMMANDS]),
            E::NoTerminal => (Kind::NeedsInput, &[docs::UNINSTALL]),
            E::Plan(PlanError::NoJoinToken) => (Kind::NeedsInput, &[docs::ADD_NODES]),
            E::NoInternalIp(_) => (Kind::NeedsInput, &[docs::ADD_NODES]),
            E::NoPipe | E::NotJoin | E::NotNewNode(_) => (Kind::NeedsInput, &[docs::ADD_NODES]),
            E::UnitFailed(failure) => return failure.clone(),
            E::NotPlan { .. } | E::Stale(_) => (Kind::Failed, &["zeatend plan --output json"]),
            E::Blocked(_) | E::HostNotReady => (Kind::Failed, &["zeatend doctor"]),
            E::Plan(_)
            | E::Host(_)
            | E::Detached(_)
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
        let failure = Failure::new(Kind::NeedsInput, "missing --address").then(docs::ADD_NODES);
        assert_eq!(
            serde_json::to_string(&failure).unwrap(),
            r#"{"kind":"needs_input","detail":"missing --address","next":["https://oss.zeabur.com/docs/zeatend/operations/add-nodes.md"]}"#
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
        assert_eq!(
            kind(InstallError::Plan(PlanError::NoJoinToken)),
            Kind::NeedsInput
        );
        let unit = Failure::new(Kind::Unreachable, "downloading").then("zeatend doctor");
        let failure = Failure::from(&InstallError::UnitFailed(unit));
        assert_eq!(failure.kind, Kind::Unreachable);
        assert_eq!(failure.next, ["zeatend doctor"]);
        assert_eq!(kind(InstallError::NotConfirmed), Kind::Failed);
        assert_eq!(kind(InstallError::HostNotReady), Kind::Failed);
        assert_eq!(kind(InstallError::Host(HostError::Random)), Kind::Failed);
    }

    #[test]
    fn next_names_commands_and_no_secret() {
        let failure = Failure::from(&InstallError::NoTerminal);
        assert_eq!(
            failure.next,
            ["https://oss.zeabur.com/docs/zeatend/operations/uninstall.md"]
        );
        let shared = Failure::from(&InstallError::SharedToken {
            path: "/etc/zeatend.yaml".into(),
            mode: 0o644,
        });
        assert_eq!(shared.next, Vec::<String>::new());
    }
}
