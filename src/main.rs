use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use eframe::egui::{self, Color32, Image};
use log::warn;

use crate::manifest::Manifest;

mod loader;
mod manifest;

const SHOW_DURATION_SECS: u64 = 60;

fn main() {
    env_logger::init();

    if let Err(err) = dotenvy::dotenv() {
        warn!("couldn't load .env: {err}");
    }

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_fullscreen(true),
        ..Default::default()
    };

    eframe::run_native(
        "eeframe",
        native_options,
        Box::new(|cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            Ok(Box::new(EEFrame::new(cc)))
        }),
    )
    .unwrap();
}

struct EEFrame {
    manifest: Manifest,
    idx: usize,
    last_image_load: Instant,
    _last_manifest_load: Instant,
}

impl EEFrame {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals {
            panel_fill: Color32::BLACK,
            ..Default::default()
        });

        let config = loader::runtime().block_on(aws_config::load_from_env());
        let client = aws_sdk_s3::Client::new(&config);
        let s3_loader =
            loader::S3Loader::new("spot-frame-photos", client, dirs::cache_dir().unwrap());
        let manifest = s3_loader
            .fetch_manifest()
            .expect("failed to fetch initial manifest");
        cc.egui_ctx.add_image_loader(Arc::new(s3_loader));

        Self {
            manifest: manifest,
            idx: 0,
            last_image_load: Instant::now(),
            _last_manifest_load: Instant::now(),
        }
    }
}

impl eframe::App for EEFrame {
    fn update(&mut self, ctx: &eframe::egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after_secs(1.0);

        if self.last_image_load.elapsed() >= Duration::from_secs(SHOW_DURATION_SECS) {
            self.last_image_load = Instant::now();
            ctx.forget_image(&format!("s3://img/{}", &self.manifest.objects[self.idx]));
            self.idx = (self.idx + 1) % self.manifest.objects.len();
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.centered_and_justified(|ui| {
                let s3_uri = format!("s3://img/{}", &self.manifest.objects[self.idx]);
                ui.add(Image::new(s3_uri).show_loading_spinner(false));
            });
        });
    }
}
