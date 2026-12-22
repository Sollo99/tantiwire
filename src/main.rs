#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod audio;
mod backend;
mod dsp;
mod mixer;
mod plugins;
mod presets;
mod ui;

use eframe::egui::{self, ViewportBuilder};

const APP_NAME: &str = "TantiWire";

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([880.0, 610.0])
            .with_min_inner_size([550.0, 450.0]),
        ..Default::default()
    };

    eframe::run_native(
        APP_NAME,
        options,
        Box::new(|context| {
            context.egui_ctx.set_theme(egui::ThemePreference::Dark);
            context.egui_ctx.set_visuals(ui::visuals());
            Ok(Box::new(app::MixerApp::new()?))
        }),
    )
}
