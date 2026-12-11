#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod desktop;
mod update;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(windows)]
    if update::run_helper() {
        return Ok(());
    }
    let files = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect();
    let (app, options) = desktop::Editor::startup(files);
    let restart = app.restart_handle();
    cpui::run(options, app)?;
    if let Some(mut command) = restart.take() {
        command.spawn()?;
    }
    Ok(())
}
