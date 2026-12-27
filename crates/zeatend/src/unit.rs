//! `apply` in a transient systemd unit, so the install goes on when the SSH session ends.
//!
//! The unit runs `zeatend apply --foreground --output json`, and the journal keeps the progress it
//! prints. When this session has a reviewed plan, the unit gets it as `--plan <file>` and applies
//! that plan, not one it makes later. This process, and any later `apply`, follows the unit's
//! journal and shows the same progress. Besides that file there is no state of our own: systemd
//! knows whether the unit runs, and the journal holds its output.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use zeatend_host::journal::{self, Followed};
use zeatend_host::progress::Event;
use zeatend_host::{files, random, systemd};
use zeatend_plan::telemetry::{Switch, Via};

use crate::failure::Failure;
use crate::{InstallError, apply, output, telemetry};

/// The start of the name of an install unit; the rest is its id and `.service`.
pub(crate) const PREFIX: &str = "zeatend-install-";

/// Where the plan and the environment of each install unit go, readable by root only.
const UNIT_DIR: &str = "/run/zeatend";

/// The environment variables the unit gets from this process. A unit does not get the
/// session's environment: downloads need the proxy, the locale and `TERM` choose the language
/// of the progress (see [`crate::i18n`]), and the experience program has its switches.
const PASSED_ENV: [&str; 16] = [
    "DO_NOT_TRACK",
    "ZEATEND_TELEMETRY",
    "LANG",
    "LANGUAGE",
    "LC_ALL",
    "LC_CTYPE",
    "LC_MESSAGES",
    "TERM",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "all_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
];

/// Follows the install unit that runs, or starts one and follows it. The unit applies the plan in
/// the file `plan`, or without one the plan it makes.
pub(crate) async fn apply(
    config: &Path,
    plan: Option<&Path>,
    via: Via,
) -> Result<(), InstallError> {
    let running = systemd::running_services(&format!("{PREFIX}*.service")).await?;
    let unit = if let Some(unit) = running.into_iter().next() {
        output::note(&(crate::i18n::messages().following_unit)(&unit));
        unit
    } else {
        let (document, _) = crate::load::document_or_defaults(config)?;
        telemetry::use_config(document.telemetry());
        telemetry::announce();
        let plan = match plan {
            Some(path) => {
                let text = std::fs::read(path).map_err(InstallError::io(path))?;
                apply::parse_reviewed(path, &text)?;
                Some(text)
            }
            None => None,
        };
        let unit = start(config, plan.as_deref(), None, via).await?;
        output::note(&(crate::i18n::messages().started_unit)(&unit));
        unit
    };
    follow(&unit).await
}

/// The command line the unit runs. `no_telemetry` passes on that the experience program is off.
pub(crate) fn command<'a>(
    zeatend: &'a str,
    config: &'a str,
    plan: Option<&'a str>,
    via: Via,
    no_telemetry: bool,
) -> Vec<&'a str> {
    let mut command = vec![zeatend, "--config", config, "--via", via.as_str()];
    command.extend(no_telemetry.then_some("--no-telemetry"));
    command.extend(["apply", "--foreground", "--output", "json"]);
    command.extend(plan.into_iter().flat_map(|plan| ["--plan", plan]));
    command
}

/// Starts `zeatend apply` in a new unit and returns the unit's name. The unit applies `plan`, the
/// JSON of a plan, or without one the plan it makes. `language`, a `LANGUAGE` value, replaces the
/// session's, so the unit reports in the language the screens show. `via` says how the person
/// started it.
pub(crate) async fn start(
    config: &Path,
    plan: Option<&[u8]>,
    language: Option<&str>,
    via: Via,
) -> Result<String, InstallError> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    // `journalctl --unit` shows every run of a unit name, so no two installs share one.
    let id = format!("{PREFIX}{secs}-{}", random::hex(6)?);
    let unit = format!("{id}.service");
    files::make_dir(Path::new(UNIT_DIR), 0o700)?;
    let plan_file = match plan {
        Some(plan) => {
            let path = PathBuf::from(UNIT_DIR).join(format!("{id}.plan.json"));
            files::write(&path, 0o600, plan)?;
            Some(path)
        }
        None => None,
    };
    let zeatend = std::env::current_exe().map_err(InstallError::CurrentExe)?;
    // Relative paths in the configuration, such as `tokenFile`, stay relative to this directory.
    let dir = std::env::current_dir().map_err(InstallError::WorkingDir)?;
    let config = dir.join(config);
    let utf8 = |path: &Path| {
        path.to_str()
            .map(str::to_owned)
            .ok_or_else(|| InstallError::NotUtf8(path.to_owned()))
    };
    let (zeatend, config, dir) = (utf8(&zeatend)?, utf8(&config)?, utf8(&dir)?);
    let plan_file = plan_file.as_deref().map(utf8).transpose()?;
    let mut env: Vec<(&str, String)> = PASSED_ENV
        .into_iter()
        .filter(|name| language.is_none() || *name != "LANGUAGE")
        .filter_map(|name| std::env::var(name).ok().map(|value| (name, value)))
        .collect();
    env.extend(language.map(|language| ("LANGUAGE", language.to_owned())));
    let env_file = format!("{UNIT_DIR}/{id}.env");
    files::write(
        Path::new(&env_file),
        0o600,
        systemd::environment_file(&env).as_bytes(),
    )?;
    systemd::run_transient(&systemd::Transient {
        unit: &unit,
        description: "zeatend apply",
        dir: &dir,
        env_file: &env_file,
        command: &command(
            &zeatend,
            &config,
            plan_file.as_deref(),
            via,
            telemetry::switch() == Switch::Off,
        ),
    })
    .await?;
    Ok(unit)
}

/// Shows the progress of `unit` from its first line until it ends.
async fn follow(unit: &str) -> Result<(), InstallError> {
    let mut last = None;
    let followed = tokio::select! {
        followed = journal::follow(unit, |text| show(text, &mut last)) => followed?,
        _ = tokio::signal::ctrl_c() => return Err(InstallError::Detached(unit.to_owned())),
    };
    match (last, followed) {
        (Some(Event::Failed { error, kind, next }), _) => {
            let mut failure = Failure::new(kind, error);
            failure.next = next;
            Err(InstallError::UnitFailed(failure))
        }
        (Some(_), _) => Ok(()),
        (None, Followed::Stopped | Followed::Ended) => {
            Err(InstallError::UnitEnded(unit.to_owned()))
        }
    }
}

/// Shows one line of the unit's output, and stops at the last event. A line that is not an event,
/// such as a panic message, shows as a note.
fn show(text: &str, last: &mut Option<Event>) -> ControlFlow<()> {
    match Event::parse(text) {
        Some(event) if event.is_last() => {
            *last = Some(event);
            ControlFlow::Break(())
        }
        Some(event) => {
            output::emit(&event);
            ControlFlow::Continue(())
        }
        None => {
            output::note(text);
            ControlFlow::Continue(())
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_last_event_ends_the_follow() {
        let mut last = None;
        assert_eq!(
            show(
                &json!({"event": "step", "text": "Checking the host"}).to_string(),
                &mut last
            ),
            ControlFlow::Continue(())
        );
        assert_eq!(show("not an event", &mut last), ControlFlow::Continue(()));
        assert_eq!(last, None);
        assert_eq!(
            show(
                &json!({"event": "failed", "error": "no"}).to_string(),
                &mut last
            ),
            ControlFlow::Break(())
        );
        assert_eq!(
            last,
            Some(Event::Failed {
                error: "no".to_owned(),
                kind: zeatend_host::progress::Kind::Failed,
                next: Vec::new()
            })
        );
    }
}
