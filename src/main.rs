#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod desktop;
mod display;
mod http;
mod report;
mod update;

use crate::desktop::i18n::InterfaceLanguage;
use report::Report;
use std::{error::Error, path::PathBuf, process::ExitCode};

/// Why JoyText ends, and whether the user is told in a dialog.
struct Failure {
    error: Box<dyn Error>,
    language: InterfaceLanguage,
    dialog: bool,
}

fn main() -> ExitCode {
    #[cfg(windows)]
    if update::run_helper() {
        return ExitCode::SUCCESS;
    }
    let files: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect();
    // Before anything that may fail or panic, so that neither is lost when started from
    // the desktop, where standard error is nowhere in sight.
    let report = Report::open(desktop::config_dir());
    report::watch_panics(report.clone());
    match launch(&files, report.as_ref()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            if failure.dialog {
                report::failed(report.as_ref(), failure.error.as_ref(), failure.language);
            }
            ExitCode::FAILURE
        }
    }
}

/// Runs the editor, starting it once more through another display server when that may work.
fn launch(files: &[PathBuf], report: Option<&Report>) -> Result<(), Failure> {
    let (app, options) = desktop::Editor::startup(files.to_vec());
    let language = app.language();
    let restart = app.restart_handle();
    let error = match cpui::run(options, app) {
        Ok(()) => {
            if let Some(mut command) = restart.take()
                && let Err(error) = command.spawn()
            {
                // The window is closed and the files saved: the restart alone is unfinished.
                report::record(report, "could not restart", &error);
                return Err(Failure {
                    error: Box::new(error),
                    language,
                    dialog: false,
                });
            }
            return Ok(());
        }
        Err(error) => error,
    };
    let error: Box<dyn Error> = Box::new(error);
    // The editor is gone with the event loop, so its recovery locks are free for the new start.
    if std::env::var_os(display::SWITCHED).is_none()
        && let Some(server) = display::alternative()
        && let Ok(mut command) = update::relaunch()
    {
        report::record(
            report,
            &format!("could not start here; starting again through {server:?} after"),
            error.as_ref(),
        );
        command.args(files).env(display::SWITCHED, "1");
        server.select(&mut command);
        if command.spawn().is_ok() {
            return Ok(());
        }
    }
    Err(Failure {
        error,
        language,
        dialog: true,
    })
}
