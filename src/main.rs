#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core;
mod ui;

use eframe::egui;
use ui::app::SmartPatchApp;

fn main() -> eframe::Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("SmartPatch Studio (Rust) — V4.0 Core Edition")
        .with_inner_size([1340.0, 860.0])
        .with_min_inner_size([980.0, 640.0]);

    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/app_icon.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "SmartPatch Studio (Rust)",
        options,
        Box::new(|cc| Ok(Box::new(SmartPatchApp::new(cc)))),
    )
}
