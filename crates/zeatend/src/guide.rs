//! `zeatend guide`: the steps to use zeatend, compiled into the binary so they match its version.

use std::process::ExitCode;

use crate::output;

/// A topic: its name, one line on it and its Markdown.
struct Topic {
    name: &'static str,
    summary: &'static str,
    text: &'static str,
}

const TOPICS: [Topic; 6] = [
    Topic {
        name: "install",
        summary: "get zeatend on a server, then plan, review and apply",
        text: include_str!("guide/install.md"),
    },
    Topic {
        name: "join",
        summary: "join a server to a cluster with a configuration that has a join section",
        text: include_str!("guide/join.md"),
    },
    Topic {
        name: "add-node",
        summary: "print the join commands on a cluster server, then run them on the new one",
        text: include_str!("guide/add-node.md"),
    },
    Topic {
        name: "check",
        summary: "doctor and its exit codes",
        text: include_str!("guide/check.md"),
    },
    Topic {
        name: "uninstall",
        summary: "remove the cluster from a server",
        text: include_str!("guide/uninstall.md"),
    },
    Topic {
        name: "output",
        summary: "plan --json, apply --json lines and exit codes",
        text: include_str!("guide/output.md"),
    },
];

/// Prints the topic list, or the steps of `topic`. An unknown topic exits 2.
pub(crate) fn run(topic: Option<&str>) -> ExitCode {
    let Some(name) = topic else {
        output::stdout(&index());
        return ExitCode::SUCCESS;
    };
    if let Some(topic) = TOPICS.iter().find(|topic| topic.name == name) {
        output::stdout(topic.text.trim_end());
        return ExitCode::SUCCESS;
    }
    output::err(&format!("error: no guide topic `{name}`\n\n{}", topics()));
    ExitCode::from(2)
}

/// The topics, one line each.
fn topics() -> String {
    let lines = TOPICS
        .iter()
        .map(|topic| format!("  {:<10} {}", topic.name, topic.summary))
        .collect::<Vec<_>>();
    format!("Topics, for `zeatend guide TOPIC`:\n{}", lines.join("\n"))
}

/// What `zeatend guide` prints alone.
fn index() -> String {
    format!(
        "zeatend {version} installs K3s, RKE2 or KubeSolo on this Linux host from one \
         configuration file, and joins hosts to the cluster.\n\n\
         {topics}\n\n\
         Rules:\n\
         - Run zeatend on the host itself, as root, over SSH.\n\
         - Show the person the plan and wait for a yes before `zeatend apply`.\n\
         - A join token is a secret. Never print it into chat.\n\
         - Without a terminal, `zeatend` alone exits 4. Use a command.",
        version = env!("CARGO_PKG_VERSION"),
        topics = topics(),
    )
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;
    use clap::error::ErrorKind;

    use super::*;
    use crate::Cli;

    /// The `zeatend` command lines in the fenced blocks of `text`, without `sudo` and a redirect.
    fn commands(text: &str) -> Vec<Vec<String>> {
        let mut fenced = false;
        let mut lines = Vec::new();
        for line in text.lines() {
            if line.starts_with("```") {
                fenced = !fenced;
                continue;
            }
            let line = line.trim();
            let line = line.strip_prefix("sudo ").unwrap_or(line);
            if !fenced || !line.starts_with("zeatend ") {
                continue;
            }
            let line = line.split_once(" > ").map_or(line, |(command, _)| command);
            lines.push(line.split_whitespace().map(str::to_owned).collect());
        }
        lines
    }

    #[test]
    fn every_command_in_every_topic_parses() {
        let mut seen = 0;
        for topic in &TOPICS {
            for args in commands(topic.text) {
                seen += 1;
                match Cli::try_parse_from(&args) {
                    Ok(_) => {}
                    Err(error) if error.kind() == ErrorKind::DisplayVersion => {}
                    Err(error) => panic!("{}: {args:?}: {error}", topic.name),
                }
            }
        }
        assert!(seen > 0);
    }

    #[test]
    fn a_line_with_sudo_and_a_redirect_is_a_command() {
        let text = "```sh\nsudo zeatend plan --json > plan.json\n```\nzeatend nonsense\n";
        assert_eq!(commands(text), [["zeatend", "plan", "--json"]]);
    }

    #[test]
    fn topics_have_unique_names_and_the_index_lists_them() {
        let index = index();
        for (at, topic) in TOPICS.iter().enumerate() {
            assert!(
                index.contains(&format!("  {:<10} ", topic.name)),
                "{}",
                topic.name
            );
            assert!(TOPICS[..at].iter().all(|other| other.name != topic.name));
        }
        assert!(index.contains(env!("CARGO_PKG_VERSION")));
        assert!(index.contains("wait for a yes"));
        assert!(index.contains("secret"));
    }
}
