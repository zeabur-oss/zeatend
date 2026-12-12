//! The install screens: `zeatend` with no command, in English, 繁體中文 or 简体中文.
//!
//! Four screens lead to an install: Server (the host, the distribution and the host checks),
//! Access (the address and names of the API server), Review (the plan) and Install. The choices
//! go into the configuration file, and the install runs in a systemd unit as `zeatend apply`
//! does, so it goes on when the SSH session ends. When an install unit already runs, the screens
//! open on the Install screen and follow it.

mod app;
mod draw;
mod host;
#[cfg(test)]
mod shots;
#[cfg(test)]
mod svg;
mod text;

use std::io::IsTerminal as _;
use std::ops::ControlFlow;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event as TermEvent, KeyEvent, KeyEventKind};
use tokio::sync::mpsc::{self, UnboundedSender};
use zeatend_host::progress::Event;
use zeatend_host::{files, journal, preflight, systemd};
use zeatend_plan::config::{Config, Document, Role};
use zeatend_plan::telemetry::{self as events, Via};

use self::app::{Action, App, Choices, End, Review};
use crate::i18n::{self, Lang, Screens};
use crate::{InstallError, apply, load, output, unit};

/// Opens the screens, and prints the result when they close.
pub(crate) async fn run(config: &Path) -> ExitCode {
    let (lang, no_cjk) = i18n::from_process_env();
    let lang = if no_cjk.is_some() { Lang::En } else { lang };
    let words = lang.messages().screens;
    if !(std::io::stdin().is_terminal() && std::io::stdout().is_terminal()) {
        output::err(words.no_terminal);
        return ExitCode::from(2);
    }
    let app = match prepare(config, lang, no_cjk, words).await {
        Ok(app) => app,
        Err(error) => {
            output::err(&format!("error: {error}"));
            return ExitCode::FAILURE;
        }
    };
    match show(app, config).await {
        Ok((app, action)) => finish(&app, &action),
        Err(error) => {
            output::err(&format!("error: {error}"));
            ExitCode::FAILURE
        }
    }
}

/// The screens to open: the Install screen when an install unit runs, else the Server screen.
async fn prepare(
    config: &Path,
    lang: Lang,
    no_cjk: Option<i18n::NoCjk>,
    words: &Screens,
) -> Result<App, InstallError> {
    if !preflight::is_root() {
        return Err(InstallError::ScreensNeedRoot(lang));
    }
    if !systemd::booted() {
        return Err(InstallError::ScreensNeedSystemd(lang));
    }
    let running = systemd::running_services(&format!("{}*.service", unit::PREFIX)).await?;
    if let Some(unit) = running.first() {
        return Ok(App::follow(lang, no_cjk, unit));
    }
    let (document, source) = load::document_or_defaults(config)?;
    crate::telemetry::use_config(document.telemetry());
    let Document::Install(install) = document else {
        let path = match source {
            load::Source::Installer => zeatend_plan::installer::CONFIG_FILE.to_owned(),
            load::Source::File | load::Source::Defaults => config.display().to_string(),
        };
        return Err(InstallError::ScreensJoin { lang, path });
    };
    output::err(words.reading_host);
    let host = host::read(install.host.require_encrypted_disk).await?;
    let choices = Choices::new(host, install, config.display().to_string(), config.exists());
    Ok(App::new(lang, no_cjk, choices))
}

/// Shows the screens until they close; returns them and how they closed.
async fn show(mut app: App, config: &Path) -> Result<(App, Action), InstallError> {
    let mut terminal = ratatui::try_init().map_err(InstallError::Terminal)?;
    let action = event_loop(&mut terminal, &mut app, config).await;
    ratatui::restore();
    Ok((app, action?))
}

/// A key press, or the terminal changed size.
#[derive(Debug)]
enum Input {
    Key(KeyEvent),
    Resize,
}

// Keep a bounded replay backlog and return to input handling after each batch.
const BATCH: usize = 64;
const BACKLOG: usize = BATCH * 4;

async fn event_loop(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    config: &Path,
) -> Result<Action, InstallError> {
    let (input_tx, mut inputs) = mpsc::unbounded_channel();
    // crossterm reads the terminal with blocking calls, so a thread of its own does.
    std::thread::spawn(move || read_input(&input_tx));
    let (line_tx, mut lines) = mpsc::channel(BACKLOG);
    let mut batch = Vec::with_capacity(BATCH);
    if !app.progress.unit.is_empty() {
        follow(app.progress.unit.clone(), line_tx.clone());
    }
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    loop {
        app.progress.tick(now());
        terminal
            .draw(|frame| {
                draw::draw(frame, app);
            })
            .map_err(InstallError::Terminal)?;
        // A replay can keep lines ready for every frame. Handle waiting keys first.
        tokio::select! {
            biased;
            input = inputs.recv() => {
                let Some(input) = input else {
                    return Ok(Action::Quit);
                };
                let Input::Key(key) = input else {
                    continue;
                };
                match app.on_key(key) {
                    None => {}
                    Some(Action::Plan(choices)) => app.reviewed(review(&choices).await),
                    Some(Action::Install(choices, review)) => {
                        match install(config, &choices, &review, app.lang).await {
                            Ok(unit) => {
                                app.start(&unit);
                                follow(unit, line_tx.clone());
                            }
                            Err(error) => app.not_started(error.to_string()),
                        }
                    }
                    Some(action) => return Ok(action),
                }
            }
            _ = lines.recv_many(&mut batch, BATCH) => {
                apply_batch(&mut app.progress, &mut batch);
            }
            _ = tick.tick() => {}
        }
    }
}

/// Sends each key press and resize to `tx` until the screens close.
fn read_input(tx: &UnboundedSender<Input>) {
    while let Ok(read) = event::read() {
        let input = match read {
            TermEvent::Key(key) if key.kind == KeyEventKind::Press => Input::Key(key),
            TermEvent::Resize(..) => Input::Resize,
            TermEvent::Key(_)
            | TermEvent::FocusGained
            | TermEvent::FocusLost
            | TermEvent::Mouse(_)
            | TermEvent::Paste(_) => continue,
        };
        if tx.send(input).is_err() {
            break;
        }
    }
}

fn apply_batch(progress: &mut app::Progress, batch: &mut Vec<Option<String>>) {
    for line in batch.drain(..) {
        match line {
            Some(text) => progress.on_line(&text),
            None => progress.ended(),
        }
    }
}

async fn forward(tx: &mpsc::Sender<Option<String>>, text: String) -> ControlFlow<()> {
    let last = Event::parse(&text).is_some_and(|e| e.is_last());
    if tx.send(Some(text)).await.is_err() || last {
        ControlFlow::Break(())
    } else {
        ControlFlow::Continue(())
    }
}

/// Sends each line `unit` wrote to `tx`, then `None` when it ended.
fn follow(unit: String, tx: mpsc::Sender<Option<String>>) {
    tokio::spawn(async move {
        let followed = tokio::select! {
            () = tx.closed() => return,
            result = journal::follow_async(&unit, |text| forward(&tx, text)) => result,
        };
        if let Err(error) = followed {
            drop(tx.send(Some(error.to_string())).await);
        }
        drop(tx.send(None).await);
    });
}

/// The plan of `config` made from this host, for the Review screen.
async fn review(config: &Config) -> Result<Review, String> {
    config.check().map_err(|e| e.to_string())?;
    let plan = apply::install_plan(config).await;
    crate::telemetry::planned(
        crate::telemetry::run(config.distribution, Role::Server, events::Action::Install),
        &plan,
    );
    Ok(Review::new(config, plan.map_err(|e| e.to_string())?))
}

/// Writes the configuration to `path` and starts the install unit, which reports in `lang` and
/// applies the plan `review` showed.
async fn install(
    path: &Path,
    config: &Config,
    review: &Review,
    lang: Lang,
) -> Result<String, InstallError> {
    let json = serde_json::to_string_pretty(&review.plan).map_err(|e| InstallError::Serialize {
        what: "plan",
        reason: e.to_string(),
    })?;
    let yaml = serde_saphyr::to_string(config).map_err(|e| InstallError::Serialize {
        what: "configuration",
        reason: e.to_string(),
    })?;
    files::write(path, 0o600, yaml.as_bytes())?;
    unit::start(
        path,
        Some(json.as_bytes()),
        Some(lang.language_env()),
        Via::Tui,
    )
    .await
}

/// Seconds since the Unix epoch.
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Prints what the closed screens leave to the terminal, and the exit code.
fn finish(app: &App, action: &Action) -> ExitCode {
    let words = app.lang.messages().screens;
    match (action, &app.progress.end) {
        (Action::Leave, _) => {
            output::err(&(words.left)(&app.progress.unit));
            // 128 + SIGINT, as a shell reports Ctrl-C.
            ExitCode::from(130)
        }
        (Action::Close, Some(End::Done)) => {
            for line in &app.progress.result {
                output::stdout(line);
            }
            ExitCode::SUCCESS
        }
        (Action::Close, Some(End::Failed(error))) => {
            output::err(&format!("error: {error}"));
            ExitCode::FAILURE
        }
        (Action::Quit | Action::Plan(_) | Action::Install(..) | Action::Close, _) => {
            ExitCode::from(130)
        }
    }
}

#[cfg(test)]
mod replay_tests {
    use super::*;

    #[tokio::test]
    async fn slow_replay_preserves_completion_across_batches() {
        for last in [
            Some(r#"{"event":"done"}"#),
            Some(r#"{"event":"failed","error":"failed"}"#),
            None,
        ] {
            let (tx, mut rx) = mpsc::channel(BACKLOG);
            let writer = tokio::spawn(async move {
                for i in 0..10_000 {
                    assert!(forward(&tx, i.to_string()).await.is_continue());
                }
                if let Some(text) = last {
                    assert!(forward(&tx, text.to_owned()).await.is_break());
                }
                tx.send(None).await.unwrap();
            });
            let mut progress = app::Progress::new("replay");
            let mut batch = Vec::new();
            let mut draws = 0;
            let mut peak = 0;
            while rx.recv_many(&mut batch, BATCH).await > 0 {
                peak = peak.max(rx.len() + batch.len());
                apply_batch(&mut progress, &mut batch);
                draws += 1;
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            writer.await.unwrap();
            assert_eq!(progress.log.last().unwrap(), "9999");
            assert!(draws < 200);
            println!("replay draws={draws} peak={peak}");
            match last {
                Some(text) if text.contains("done") => {
                    assert!(matches!(progress.end, Some(End::Done)));
                }
                Some(_) => {
                    assert!(matches!(progress.end, Some(End::Failed(ref msg)) if msg == "failed"));
                }
                None => assert!(matches!(progress.end, Some(End::Failed(_)))),
            }
        }
    }
}
