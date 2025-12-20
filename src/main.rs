use std::sync::Arc;

use eframe::egui::{self, Color32, Image};
use mimalloc::MiMalloc;

mod loader;
mod manifest;

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

fn main() {
    dotenvy::dotenv()
        .expect("environment variables AWS_REGION, AWS_ACCESS_KEY_ID, and AWS_SECRET_ACCESS_KEY are required");

    env_logger::init();

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_fullscreen(true),
        ..Default::default()
    };

    let config = loader::runtime().block_on(aws_config::load_from_env());
    let client = aws_sdk_s3::Client::new(&config);
    let s3_loader = loader::S3Loader::new("spot-frame-photos", client);

    eframe::run_native(
        "eeframe",
        native_options,
        Box::new(|cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            cc.egui_ctx.add_image_loader(Arc::new(s3_loader));
            Ok(Box::new(EEFrame::new(cc)))
        }),
    )
    .unwrap();
}

#[derive(Default)]
struct EEFrame {}

impl EEFrame {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals {
            panel_fill: Color32::BLACK,
            ..Default::default()
        });
        Self::default()
    }
}

impl eframe::App for EEFrame {
    fn update(&mut self, ctx: &eframe::egui::Context, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.centered_and_justified(|ui| {
                ui.add(Image::new("s3://img/knight.png").show_loading_spinner(false))
            });
        });
    }
}
