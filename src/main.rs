#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod desktop;

fn main() -> Result<(), cpui::Error> {
    let files = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect();
    let (app, options) = desktop::Editor::startup(files);
    cpui::run(options, app)
}
