//! `zeatend guide`: the steps and rules for an agent, compiled into the binary so they match its
//! version.

use std::process::ExitCode;

use clap::ValueEnum;

use crate::output;

/// Options of `zeatend guide`.
#[derive(Debug, clap::Args)]
pub(crate) struct GuideArgs {
    /// The topic to print. Without one, print the topics and the rules.
    #[arg(value_enum)]
    topic: Option<Topic>,
}

/// A topic of the guide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Topic {
    /// Get zeatend on a server, then plan, review and apply.
    Install,
    /// Join a server to a cluster with a configuration that has a join section.
    Join,
    /// Print the join commands on a cluster server, then run them on the new one.
    AddNode,
    /// Doctor and its exit codes.
    Check,
    /// Remove the cluster from a server.
    Uninstall,
    /// What the commands print, and their exit codes.
    Output,
}

impl Topic {
    /// The topic's Markdown.
    pub(crate) const fn text(self) -> &'static str {
        match self {
            Self::Install => include_str!("guide/install.md"),
            Self::Join => include_str!("guide/join.md"),
            Self::AddNode => include_str!("guide/add-node.md"),
            Self::Check => include_str!("guide/check.md"),
            Self::Uninstall => include_str!("guide/uninstall.md"),
            Self::Output => include_str!("guide/output.md"),
        }
    }
}

/// The rules for every task, printed by `zeatend guide`.
pub(crate) const RULES: &str = include_str!("guide/rules.md");

pub(crate) fn run(args: &GuideArgs) -> ExitCode {
    match args.topic {
        Some(topic) => output::stdout(topic.text().trim_end()),
        None => output::stdout(index().trim_end()),
    }
    ExitCode::SUCCESS
}

/// The version, the topics with one line each, and the rules.
fn index() -> String {
    let topics: Vec<String> = Topic::value_variants()
        .iter()
        .filter_map(ValueEnum::to_possible_value)
        .map(|value| {
            let help = value.get_help().map_or_default(ToString::to_string);
            format!("  {:<11} {help}", value.get_name())
        })
        .collect();
    format!(
        "zeatend {}: install K3s, RKE2 or KubeSolo on this Linux host from one configuration \
         file, and join hosts to the cluster.\n\nTopics (zeatend guide <topic>):\n{}\n\n{RULES}",
        env!("CARGO_PKG_VERSION"),
        topics.join("\n"),
    )
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;
    use clap::error::ErrorKind;

    use super::*;
    use crate::Cli;

    /// The `zeatend` command lines in the fenced blocks of `text`, split into words: `\`
    /// continuations joined, a leading `sudo` and a trailing pipe or redirect left out.
    fn commands(text: &str) -> Vec<Vec<String>> {
        let mut found = Vec::new();
        let mut fenced = false;
        let mut pending = String::new();
        for line in text.lines().map(str::trim) {
            if line.starts_with("```") {
                fenced = !fenced;
                continue;
            }
            if !fenced {
                continue;
            }
            if let Some(head) = line.strip_suffix('\\') {
                pending.push_str(head);
                continue;
            }
            pending.push_str(line);
            let full = std::mem::take(&mut pending);
            let full = full.strip_prefix("sudo ").unwrap_or(&full);
            if full.starts_with("zeatend ") {
                let command = full.split(" | ").next().unwrap_or_default();
                let command = command.split(" > ").next().unwrap_or_default();
                found.push(words(command));
            }
        }
        found
    }

    /// Splits on spaces, keeping double-quoted words whole.
    fn words(command: &str) -> Vec<String> {
        let mut words = Vec::new();
        let mut word = String::new();
        let mut quoted = false;
        for ch in command.chars() {
            match ch {
                '"' => quoted = !quoted,
                ' ' if !quoted => words.push(std::mem::take(&mut word)),
                _ => word.push(ch),
            }
        }
        words.push(word);
        words.retain(|word| !word.is_empty());
        words
    }

    /// Every `zeatend` line in the guide parses, so the guide keeps up with the commands.
    #[test]
    fn every_command_in_the_guide_parses() {
        let texts = Topic::value_variants()
            .iter()
            .map(|topic| topic.text())
            .chain([RULES]);
        let found: Vec<_> = texts.flat_map(commands).collect();
        assert!(!found.is_empty(), "the guide shows zeatend commands");
        for args in found {
            if let Err(error) = Cli::try_parse_from(&args) {
                assert_eq!(error.kind(), ErrorKind::DisplayVersion, "{args:?}: {error}");
            }
        }
    }

    #[test]
    fn continuations_sudo_pipes_and_redirects_are_one_command() {
        let text = "```sh\nsudo zeatend plan \\\n  --config \"my one.yaml\" --output json | jq . > plan.json\n```\n";
        assert_eq!(
            commands(text),
            [[
                "zeatend",
                "plan",
                "--config",
                "my one.yaml",
                "--output",
                "json"
            ]]
        );
    }

    /// An unknown topic is an invalid command line, which exits 2 and lists the topics.
    #[test]
    fn an_unknown_topic_lists_the_topics() {
        let error =
            Cli::try_parse_from(["zeatend", "guide", "nope"]).expect_err("nope is not a topic");
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert_eq!(error.exit_code(), 2);
        assert!(error.to_string().contains("add-node"), "{error}");
    }

    #[test]
    fn the_index_lists_every_topic_and_the_rules() {
        let index = index();
        for topic in Topic::value_variants() {
            let name = topic.to_possible_value().expect("every topic has a name");
            assert!(index.contains(name.get_name()), "{index}");
        }
        assert!(index.contains(RULES));
    }
}
