//! Quietus : gestionnaire de telemetrie Windows 11, controle par l'utilisateur.
//! Interface graphique asynchrone (egui) et adaptateurs Win32 natifs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod catalog;
mod engine;
mod gui;
mod icon;
mod model;
mod platform;
mod ports;
mod ui_filters;
mod worker;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1040.0, 680.0])
            .with_min_inner_size([820.0, 520.0])
            .with_title("Quietus")
            .with_icon(icon::app_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "Quietus",
        options,
        Box::new(|cc| Ok(Box::new(gui::QuietusApp::new(cc.egui_ctx.clone())))),
    )
}
