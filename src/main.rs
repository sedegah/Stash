#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod downloader;
mod icon;

use eframe::egui;
use std::sync::Arc;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Stash")
            .with_icon(Arc::new(icon::window_icon()))
            .with_inner_size([1160.0, 760.0])
            .with_min_inner_size([860.0, 600.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Stash",
        options,
        Box::new(|cc| Ok(Box::new(app::StashApp::new(cc)))),
    )
}
