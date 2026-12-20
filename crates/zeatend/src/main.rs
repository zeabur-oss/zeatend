//! `zeatend`: installs K3s, RKE2 or `KubeSolo` on this Linux host, hardened to the CIS
//! benchmark, from one configuration file.

mod apply;
mod doctor;
mod failure;
mod guide;
mod i18n;
mod installer;
mod join;
mod kubesolo;
mod load;
mod node;
mod output;
mod registry;
mod render;
mod screens;
mod telemetry;
mod uninstall;
mod unit;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand, ValueEnum};
use jiff::SignedDuration;
use zeatend_host::HostError;
use zeatend_host::progress::{Event, Kind};
use zeatend_plan::PlanError;
use zeatend_plan::config::{Document, Role};
use zeatend_plan::finding::Finding;
use zeatend_plan::precondition::Stale;
use zeatend_plan::telemetry::Via;

use crate::failure::Failure;

/// Install K3s, RKE2 or `KubeSolo` on this Linux host, hardened to the CIS benchmark, from one
/// configuration file. A file with a `join` section joins this host to an existing K3s or RKE2
/// cluster instead. Without a command, zeatend opens its install screens, which need a terminal.
///
/// Agents and scripts: run `zeatend guide` first. It lists the steps to install, join, add a
/// node, check and uninstall.
#[derive(Debug, Parser)]
#[command(name = "zeatend", version, about)]
struct Cli {
    /// The configuration file. When it does not exist, the defaults apply: K3s on this host.
    #[arg(long, short, global = true, default_value = load::DEFAULT_CONFIG)]
    config: PathBuf,
    /// Send nothing to the experience program.
    #[arg(long, global = true)]
    no_telemetry: bool,
    /// `json` prints the result of `plan` and `doctor` as one JSON document, the progress of
    /// `apply` as JSON lines, and an error as one JSON object on stderr.
    #[arg(long, global = true, value_enum, default_value_t = OutputFormat::Text)]
    output: OutputFormat,
    /// How the person started this run; the install screens start their unit with `tui`.
    #[arg(long, global = true, hide = true, value_enum, default_value_t = ViaArg::Cli)]
    via: ViaArg,
    /// The command to run; without one, the install screens open.
    #[command(subcommand)]
    command: Option<Command>,
}

/// Output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum OutputFormat {
    /// Text for people.
    Text,
    /// JSON.
    Json,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Show what `apply` would install and run its host checks, without changing anything.
    ///
    /// With `--output json` it prints the plan as JSON, without the host checks. `apply --plan`
    /// takes this output.
    Plan,
    /// Install, or bring an existing install in line with the configuration. Safe to run again.
    ///
    /// On a host with systemd the install runs in the unit `zeatend-install-<id>.service` and
    /// goes on when this session ends. Running `apply` again while it runs shows its progress
    /// instead of starting another install.
    Apply {
        /// Run the install in this process, not in a systemd unit. It stops when the session ends.
        #[arg(long)]
        foreground: bool,
        /// Apply the plan in this file, which `plan --output json` printed. Nothing changes when
        /// the host or the configuration changed since then: a file the plan writes, the installed
        /// release or the install record.
        #[arg(long, value_name = "FILE")]
        plan: Option<PathBuf>,
    },
    /// Remove K3s, RKE2 or KubeSolo and zeatend's files from this host. Volumes stay. Safe to run
    /// again.
    Uninstall {
        /// Remove without asking first.
        #[arg(long, short)]
        yes: bool,
        /// Also remove the volumes: the local-path storage of K3s and KubeSolo,
        /// /var/lib/zeabur/storage and /var/lib/longhorn.
        #[arg(long)]
        delete_volumes: bool,
    },
    /// Check this host and the cluster on it. Exits 0 when all is well, 1 for a warning, 2 for
    /// something critical and 3 when the checks cannot run, as monitoring plugins do. With
    /// `--output json` it prints one report.
    Doctor {
        /// On a cluster server, verify this worker with two temporary Pods instead of running host
        /// checks.
        #[arg(long)]
        node: Option<String>,
    },
    /// Print the steps and rules for an agent: `guide` lists the topics and the rules, `guide
    /// TOPIC` prints one. Start here without a terminal.
    Guide(guide::GuideArgs),
    /// Add nodes to this K3s or RKE2 cluster. Run it on a server.
    Node {
        #[command(subcommand)]
        command: NodeCommand,
    },
}

#[derive(Debug, Subcommand)]
enum NodeCommand {
    /// Print the configuration and commands that join a new VM to this cluster, with a join
    /// token. The new VM's `zeatend plan` checks the ports and the distance to this server first.
    Add {
        /// What the new VM runs: a worker, or another server.
        #[arg(long, value_enum, default_value_t = NodeRole::Worker)]
        role: NodeRole,
        /// The address the new VM reaches this server at; by default this node's `InternalIP`.
        #[arg(long)]
        address: Option<String>,
        /// How long a worker's token can join nodes, such as `30m` or `2h`; at most `24h`.
        #[arg(long, default_value = "1h", value_parser = parse_ttl)]
        ttl: Duration,
    },
    /// Write the join configuration that `node add` prints, read from stdin, to the configuration
    /// file with mode 0600. Run it as root on the new VM, at the end of a pipe from `node add`.
    Join,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum ViaArg {
    Cli,
    Tui,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum NodeRole {
    Worker,
    Server,
}

/// A lifetime such as `30m` or `2h`, in jiff's friendly format, from one minute to a day.
fn parse_ttl(text: &str) -> Result<Duration, String> {
    let bad = || format!("`{text}` is not a time from 1m to 24h, such as 30m or 2h");
    let ttl = text
        .parse::<SignedDuration>()
        .ok()
        .and_then(|ttl| Duration::try_from(ttl).ok())
        .ok_or_else(bad)?;
    (Duration::from_mins(1)..=Duration::from_hours(24))
        .contains(&ttl)
        .then_some(ttl)
        .ok_or_else(bad)
}

/// Why zeatend stopped.
#[derive(Debug, thiserror::Error)]
enum InstallError {
    #[error(transparent)]
    Plan(#[from] PlanError),
    #[error(transparent)]
    Host(#[from] HostError),
    /// The person stopped following the install unit, which goes on.
    #[error(
        "stopped following {0}; the install goes on. Run `sudo zeatend apply` to follow it again."
    )]
    Detached(String),
    /// The install unit reported this failure.
    #[error("{}", .0.detail)]
    UnitFailed(Failure),
    /// The install unit ended and reported no result.
    #[error("{0} ended without a result; see `journalctl -u {0}`")]
    UnitEnded(String),
    /// A finding of the plan that stops `apply`.
    #[error("{}", (i18n::ENGLISH.finding)(.0))]
    Blocked(Finding),
    /// A host check failed.
    #[error("{}", i18n::messages().host_not_ready)]
    HostNotReady,
    /// A step that `apply` started out of the order of its list: a bug in zeatend.
    #[error("zeatend started the step {found} where its list has {expected}; report this bug")]
    StepOrder {
        /// The next step of the list.
        expected: &'static str,
        /// The step it started.
        found: &'static str,
    },
    /// The plan of K3s has no `install.sh`.
    #[error("no install.sh for K3s in the plan")]
    NoInstallScript,
    /// A configuration file that others can read holds a join token.
    #[error("{} holds a join token and others can read it (mode {mode:o}); chmod 0600 {0}", .path.display())]
    SharedToken {
        /// The file.
        path: PathBuf,
        /// Its permission bits.
        mode: u32,
    },
    /// A file that must be UTF-8 text is not.
    #[error("{}: not text", .0.display())]
    NotText(PathBuf),
    /// A path that must be UTF-8 is not.
    #[error("{}: not UTF-8", .0.display())]
    NotUtf8(PathBuf),
    /// A file that is not an install record.
    #[error("{}: not an install record", .0.display())]
    NotRecord(PathBuf),
    /// A file that is not a plan from `plan --output json`.
    #[error("{}", (i18n::messages().not_plan)(&.path.display().to_string(), .reason))]
    NotPlan {
        /// The file.
        path: PathBuf,
        /// Why it is not one.
        reason: String,
    },
    /// The reviewed plan no longer holds.
    #[error("{}", (i18n::messages().stale)(.0))]
    Stale(Stale),
    /// Data that could not be written as JSON or YAML.
    #[error("{what}: {reason}")]
    Serialize {
        /// What was written.
        what: &'static str,
        /// Why it failed.
        reason: String,
    },
    /// The path of the running zeatend could not be read.
    #[error("finding the zeatend binary: {0}")]
    CurrentExe(#[source] std::io::Error),
    /// The working directory could not be read.
    #[error("the working directory: {0}")]
    WorkingDir(#[source] std::io::Error),
    /// The terminal failed.
    #[error("the terminal: {0}")]
    Terminal(#[source] std::io::Error),
    /// Standard input could not be read.
    #[error("standard input: {0}")]
    Stdin(#[source] std::io::Error),
    /// `node join` without a pipe on stdin.
    #[error(
        "node join reads the configuration from a pipe: ssh <server> sudo zeatend node add | sudo zeatend node join"
    )]
    NoPipe,
    /// `node join` read something other than a join configuration.
    #[error("stdin holds no join configuration; check the output of node add")]
    NotJoin,
    /// `node join` would replace the configuration of an installed node.
    #[error("{} holds an install configuration; this host is not a new node", .0.display())]
    NotNewNode(PathBuf),
    /// `node add` on a `KubeSolo` host.
    #[error("KubeSolo runs one node; a node joins K3s or RKE2 only")]
    KubeSoloTakesNoNodes,
    /// `node add` on a host without an admin kubeconfig of K3s or RKE2.
    #[error("no K3s or RKE2 admin kubeconfig here: run node add on a server of the cluster")]
    NotAServer,
    /// `node add --role server` on a K3s cluster without etcd.
    #[error(
        "this K3s cluster keeps its data in SQLite, and a server joins only a cluster on etcd. Add \
         `clusterInit: true` to the zeatend configuration of this server and run `zeatend apply`: \
         K3s moves the data to embedded etcd when it restarts. Then run node add again"
    )]
    K3sWithoutEtcd,
    /// `node add --role server` on a K3s cluster that runs a network plugin of its own.
    #[error(
        "this K3s cluster runs a network plugin of its own (`flannel-backend: none`), and a server \
         that joins runs K3s's flannel. Add workers to this cluster instead"
    )]
    K3sOwnNetwork,
    /// The host has no node name.
    #[error("this host has no node name: is it a server?")]
    NoNodeName,
    /// The kubelet's certificate names no node.
    #[error("the kubelet's certificate names no node")]
    NoKubeletNode,
    /// The cluster has no node of this name.
    #[error("the cluster has no node {0}")]
    NoSuchNode(String),
    /// A node without an `InternalIP` address.
    #[error("node {0} has no InternalIP; name the address with --address")]
    NoInternalIp(String),
    /// The screens need root.
    #[error("{}", .0.messages().screens.needs_root)]
    ScreensNeedRoot(i18n::Lang),
    /// The screens need systemd.
    #[error("{}", .0.messages().screens.needs_systemd)]
    ScreensNeedSystemd(i18n::Lang),
    /// The screens install the first node; this configuration file joins one.
    #[error("{}", (.lang.messages().screens.joins)(.path))]
    ScreensJoin {
        /// The language of the screens.
        lang: i18n::Lang,
        /// The configuration file.
        path: String,
    },
    /// An install unit runs, so `uninstall` stops.
    #[error(
        "nothing was removed: an install runs in {0}. Wait for it to end, or stop it with \
         `systemctl stop {0}`, and run uninstall again"
    )]
    InstallRuns(String),
    /// Volumes on a file system that the uninstall unmounts.
    #[error(
        "nothing was removed: the volumes in {path} are on the file system mounted at {mount}. \
         The uninstall unmounts it when it stops the node, and then cannot keep or remove the \
         volumes on it. Unmount it, and run uninstall again: the volumes stay on that file system"
    )]
    VolumesOnMount {
        /// The volumes.
        path: &'static str,
        /// The mount point.
        mount: String,
    },
    /// `uninstall` without `--yes` and without a terminal to ask on.
    #[error(
        "nothing was removed: there is no terminal to ask on; run `zeatend uninstall --yes` to \
         remove without the question"
    )]
    NoTerminal,
    /// The person did not confirm the uninstall.
    #[error("nothing was removed")]
    NotConfirmed,
    /// Processes stay in a cgroup after `SIGKILL`.
    #[error("{}: processes still run after SIGKILL; nothing was removed", .0.display())]
    ProcessesRemain(PathBuf),
    /// The volumes and their stash both exist.
    #[error(
        "{} and {} both exist; an earlier uninstall stopped with the volumes moved there. Keep \
         one of them and run uninstall again",
        .path.display(),
        .stash.display()
    )]
    StashExists {
        /// The volumes.
        path: PathBuf,
        /// Where they are moved.
        stash: PathBuf,
    },
    /// The volumes could not be moved out of the uninstall's way.
    #[error(
        "moving the volumes {} out of the uninstall's way to {}: {source}. Nothing was removed",
        .path.display(),
        .stash.display()
    )]
    Stash {
        /// The volumes.
        path: PathBuf,
        /// Where they were to go.
        stash: PathBuf,
        /// Why.
        source: std::io::Error,
    },
    /// The volumes could not be moved back.
    #[error("moving the volumes back from {} to {}: {source}", .stash.display(), .path.display())]
    Restore {
        /// Their place.
        path: PathBuf,
        /// Where they were.
        stash: PathBuf,
        /// Why.
        source: std::io::Error,
    },
}

impl InstallError {
    /// The error of an I/O operation on `path`.
    fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Self {
        let path = path.into();
        move |source| HostError::Io { path, source }.into()
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => return usage_error(&error),
    };
    let format = cli.output;
    if let Some(Command::Guide(args)) = &cli.command {
        return guide::run(args);
    }
    if cli.command.is_none() && !screens_have_a_terminal() {
        return match format {
            OutputFormat::Text => {
                output::err(NO_TERMINAL);
                ExitCode::from(Kind::NeedsInput.exit_code())
            }
            OutputFormat::Json => Failure::new(Kind::NeedsInput, NO_TERMINAL_DETAIL)
                .then("zeatend guide")
                .report(format),
        };
    }
    let via = match (&cli.command, cli.via) {
        (None, _) | (_, ViaArg::Tui) => Via::Tui,
        (Some(_), ViaArg::Cli) => Via::Cli,
    };
    telemetry::set_up(via, cli.no_telemetry);
    let Some(command) = &cli.command else {
        let code = screens::run(&cli.config).await;
        telemetry::flush(FLUSH).await;
        return code;
    };
    if let Command::Doctor { node } = command {
        return doctor::run(&cli.config, format, node.as_deref()).await;
    }
    let events = matches!(command, Command::Apply { .. }) && format == OutputFormat::Json;
    if events {
        output::print_json_events();
    }
    let result = run(&cli.config, command, format).await;
    telemetry::finished(&result);
    // Nobody waits for the install unit, so it waits for its events longer.
    telemetry::flush(if events { FLUSH_UNIT } else { FLUSH }).await;
    match result {
        Ok(()) => {
            output::emit(&Event::Done);
            ExitCode::SUCCESS
        }
        Err(error @ InstallError::Detached(_)) => {
            output::err(&error.to_string());
            // 128 + SIGINT, as a shell reports Ctrl-C.
            ExitCode::from(130)
        }
        Err(error) => {
            let failure = Failure::from(&error);
            if events {
                // The install unit's journal ends with this event; stderr tells the caller.
                output::emit(&Event::Failed {
                    error: failure.detail.clone(),
                    kind: failure.kind,
                    next: failure.next.clone(),
                });
            }
            failure.report(format)
        }
    }
}

/// Reports a command line that clap refuses. Help and the version print as they are. With
/// `--output json` anything else is a JSON failure.
fn usage_error(error: &clap::Error) -> ExitCode {
    if !error.use_stderr() || !asks_for_json(std::env::args()) {
        error.exit();
    }
    Failure::new(Kind::InvalidCommandLine, error.to_string().trim_end())
        .then("zeatend guide")
        .report(OutputFormat::Json)
}

/// Whether the arguments hold `--output json`, which clap has not parsed when it refuses them.
fn asks_for_json(args: impl IntoIterator<Item = String>) -> bool {
    let args: Vec<String> = args.into_iter().collect();
    args.iter().any(|arg| arg == "--output=json")
        || args
            .windows(2)
            .any(|pair| matches!(pair, [flag, value] if flag == "--output" && value == "json"))
}

/// What `zeatend` alone prints when the install screens have no terminal.
const NO_TERMINAL: &str = "error: the install screens need a terminal. Run `zeatend guide` for \
                           the commands to use instead";
/// The same for `--output json`, as the `detail` of the failure.
const NO_TERMINAL_DETAIL: &str =
    "the install screens need a terminal; use a command, as `zeatend guide` shows";

/// Whether the install screens can open: a terminal on stdin and on stderr, and on stdout, which
/// they draw on.
fn screens_have_a_terminal() -> bool {
    use std::io::IsTerminal as _;
    has_terminal(
        std::io::stdin().is_terminal(),
        std::io::stderr().is_terminal(),
        std::io::stdout().is_terminal(),
    )
}

/// The decision of [`screens_have_a_terminal`], from what it reads.
const fn has_terminal(stdin: bool, stderr: bool, stdout: bool) -> bool {
    stdin && stderr && stdout
}

/// How long a command waits for its events when it ends.
const FLUSH: Duration = Duration::from_secs(1);
/// How long `apply --output json`, which the install unit runs, waits for them.
const FLUSH_UNIT: Duration = Duration::from_secs(6);

async fn run(config: &Path, command: &Command, format: OutputFormat) -> Result<(), InstallError> {
    if let Command::Uninstall {
        yes,
        delete_volumes,
    } = *command
    {
        return uninstall::run(config, yes, delete_volumes).await;
    }
    if let Command::Node {
        command: NodeCommand::Add { role, address, ttl },
    } = command
    {
        let role = match role {
            NodeRole::Worker => Role::Worker,
            NodeRole::Server => Role::Server,
        };
        let (document, source) = load::document_or_defaults(config)?;
        let unprepared = node::unprepared(config, document, source)?;
        return node::add(&node::AddOptions {
            role,
            address: address.clone(),
            ttl: *ttl,
            unprepared,
        })
        .await;
    }
    if matches!(
        command,
        Command::Node {
            command: NodeCommand::Join
        }
    ) {
        return node::join(config);
    }
    if let Command::Apply {
        foreground: false,
        plan,
        ..
    } = command
        && zeatend_host::systemd::booted()
    {
        if let Ok((document, _)) = load::document_or_defaults(config) {
            telemetry::use_config(document.telemetry());
            telemetry::announce();
        }
        return unit::apply(config, plan.as_deref(), Via::Cli).await;
    }
    let reviewed = match command {
        Command::Apply {
            plan: Some(path), ..
        } => Some(apply::read_reviewed(path)?),
        Command::Apply { plan: None, .. }
        | Command::Plan
        | Command::Uninstall { .. }
        | Command::Doctor { .. }
        | Command::Guide(_)
        | Command::Node { .. } => None,
    };
    let reviewed = reviewed.as_ref();
    let (document, source) = load::document_or_defaults(config)?;
    telemetry::use_config(document.telemetry());
    let json = format == OutputFormat::Json;
    if !json {
        telemetry::announce();
    }
    if !(json && matches!(command, Command::Plan)) {
        match source {
            load::Source::File => {}
            load::Source::Installer => output::note(&(i18n::messages().no_config_installer)(
                &config.display().to_string(),
                zeatend_plan::installer::CONFIG_FILE,
            )),
            load::Source::Defaults => output::note(&(i18n::messages().no_config_defaults)(
                &config.display().to_string(),
            )),
        }
    }
    match (command, document) {
        (Command::Plan, Document::Join(config)) => join::show_plan(&config, json).await,
        (Command::Apply { .. }, Document::Join(config)) => join::apply(&config, reviewed).await,
        (Command::Plan, Document::Install(config)) => apply::show_plan(&config, json).await,
        (Command::Apply { .. }, Document::Install(config)) => apply::run(&config, reviewed).await,
        (
            Command::Uninstall { .. }
            | Command::Doctor { .. }
            | Command::Guide(_)
            | Command::Node { .. },
            _,
        ) => Ok(()),
    }
}

/// Prints `value` as indented JSON.
fn print_json(value: &impl serde::Serialize) -> Result<(), InstallError> {
    let text = serde_json::to_string_pretty(value).map_err(|e| InstallError::Serialize {
        what: "JSON",
        reason: e.to_string(),
    })?;
    output::stdout(&text);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_apply_uninstall_and_doctor_are_the_commands() {
        let cli = Cli::try_parse_from(["zeatend", "plan", "--output", "json"]).unwrap();
        assert!(matches!(cli.command.unwrap(), Command::Plan));
        assert_eq!(cli.output, OutputFormat::Json);
        assert_eq!(cli.config, PathBuf::from(load::DEFAULT_CONFIG));
        let cli = Cli::try_parse_from(["zeatend", "apply", "--config", "/tmp/c.yaml"]).unwrap();
        assert!(matches!(
            cli.command.unwrap(),
            Command::Apply {
                foreground: false,
                plan: None
            }
        ));
        assert_eq!(cli.config, PathBuf::from("/tmp/c.yaml"));
        let cli = Cli::try_parse_from(unit::command(
            "/usr/local/bin/zeatend",
            "/etc/z.yaml",
            Some("/run/zeatend/p.json"),
            Via::Tui,
            true,
        ))
        .unwrap();
        assert_eq!(cli.via, ViaArg::Tui);
        assert_eq!(cli.output, OutputFormat::Json);
        assert!(cli.no_telemetry);
        assert!(matches!(
            cli.command.unwrap(),
            Command::Apply {
                foreground: true,
                plan: Some(plan)
            } if plan == Path::new("/run/zeatend/p.json")
        ));
        assert_eq!(cli.config, PathBuf::from("/etc/z.yaml"));
        let cli = Cli::try_parse_from(unit::command(
            "/usr/local/bin/zeatend",
            "/etc/z.yaml",
            None,
            Via::Cli,
            false,
        ))
        .unwrap();
        assert_eq!(cli.via, ViaArg::Cli);
        assert!(!cli.no_telemetry);
        assert!(matches!(
            cli.command.unwrap(),
            Command::Apply { plan: None, .. }
        ));

        let cli =
            Cli::try_parse_from(["zeatend", "uninstall", "--yes", "--delete-volumes"]).unwrap();
        assert!(matches!(
            cli.command.unwrap(),
            Command::Uninstall {
                yes: true,
                delete_volumes: true
            }
        ));
        let cli = Cli::try_parse_from(["zeatend", "uninstall"]).unwrap();
        assert!(matches!(
            cli.command.unwrap(),
            Command::Uninstall {
                yes: false,
                delete_volumes: false
            }
        ));
        let cli = Cli::try_parse_from(["zeatend", "doctor"]).unwrap();
        assert!(matches!(
            cli.command.unwrap(),
            Command::Doctor { node: None }
        ));
        let cli =
            Cli::try_parse_from(["zeatend", "node", "add", "--role", "server", "--ttl", "30m"])
                .unwrap();
        assert!(matches!(
            cli.command.unwrap(),
            Command::Node {
                command: NodeCommand::Add {
                    role: NodeRole::Server,
                    address: None,
                    ttl
                }
            } if ttl == Duration::from_mins(30)
        ));
        assert!(Cli::try_parse_from(["zeatend", "plan", "--json"]).is_err());
        for removed in ["gui", "manifests", "setup-link"] {
            assert!(
                Cli::try_parse_from(["zeatend", removed]).is_err(),
                "{removed}"
            );
        }
    }

    #[test]
    fn the_screens_open_only_with_a_terminal_on_stdin_stderr_and_stdout() {
        assert!(has_terminal(true, true, true));
        assert!(!has_terminal(true, false, true));
        assert!(!has_terminal(false, true, true));
        assert!(!has_terminal(true, true, false));
        assert!(!has_terminal(false, false, false));
    }

    #[test]
    fn json_output_is_found_in_the_arguments_clap_refuses() {
        let args = |list: &[&str]| asks_for_json(list.iter().map(|arg| (*arg).to_owned()));
        assert!(args(&["zeatend", "--output", "json", "nope"]));
        assert!(args(&["zeatend", "nope", "--output=json"]));
        assert!(!args(&["zeatend", "nope"]));
        assert!(!args(&["zeatend", "--output", "text", "json"]));
    }

    #[test]
    fn a_refused_command_line_is_one_json_failure() {
        let error = Cli::try_parse_from(["zeatend", "--output", "json", "nope"]).unwrap_err();
        assert!(error.use_stderr());
        assert_eq!(error.exit_code(), 2);
    }

    #[test]
    fn a_token_lives_from_a_minute_to_a_day() {
        for (text, want) in [
            ("1m", Duration::from_mins(1)),
            ("30m", Duration::from_mins(30)),
            ("2h", Duration::from_hours(2)),
            ("24h", Duration::from_hours(24)),
            ("90m", Duration::from_mins(90)),
            ("01h", Duration::from_hours(1)),
            ("90s", Duration::from_secs(90)),
            ("1h30m", Duration::from_mins(90)),
            ("1.5h", Duration::from_mins(90)),
            ("2 hours", Duration::from_hours(2)),
        ] {
            assert_eq!(parse_ttl(text), Ok(want), "{text}");
        }
        for bad in [
            "", "0m", "59s", "25h", "1441m", "1d", "h", "-1h", "10", "1x",
        ] {
            assert!(parse_ttl(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn version_names_the_binary() {
        let err = Cli::try_parse_from(["zeatend", "--version"]).unwrap_err();
        assert_eq!(
            err.to_string().trim_end(),
            format!("zeatend {}", env!("CARGO_PKG_VERSION"))
        );
    }
}
