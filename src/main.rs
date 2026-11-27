#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
#[cfg(windows)]
mod explorer;
mod file_actions;
mod file_transfer;
mod loader;
#[cfg(target_os = "macos")]
mod macos;
mod model;
mod persistence;

fn main() -> eframe::Result {
    let directory = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let options = eframe::NativeOptions {
        persist_window: true,
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 900.0])
            .with_min_inner_size([640.0, 480.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "Screenshot Browser",
        options,
        Box::new(move |cc| Ok(Box::new(app::Viewer::new(cc, directory)))),
    )
}
