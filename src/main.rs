use std::{
    ops::Index,
    sync::Arc,
    time::{Duration, Instant},
};

use eframe::egui::{self, Color32, Image};
use mimalloc::MiMalloc;

use crate::manifest::Manifest;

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

#[derive(Default)]
struct EEFrame {
    manifest: Option<Manifest>,
    idx: usize,
    last_image_load: Option<Instant>,
    last_manifest_load: Option<Instant>,
}

impl EEFrame {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals {
            panel_fill: Color32::BLACK,
            ..Default::default()
        });

        let config = loader::runtime().block_on(aws_config::load_from_env());
        let client = aws_sdk_s3::Client::new(&config);
        let response = loader::runtime()
            .block_on(
                client
                    .get_object()
                    .bucket("spot-frame-photos")
                    .key("manifest.json")
                    .send(),
            )
            .unwrap();
        let bytes = loader::runtime()
            .block_on(response.body.collect())
            .unwrap()
            .to_vec();
        let manifest: Manifest = serde_json::from_slice(&bytes).unwrap();

        let s3_loader = loader::S3Loader::new("spot-frame-photos", client);
        cc.egui_ctx.add_image_loader(Arc::new(s3_loader));

        Self {
            manifest: Some(manifest),
            idx: 0,
            last_image_load: Some(Instant::now()),
            last_manifest_load: None,
        }
    }
}
impl eframe::App for EEFrame {
    fn update(&mut self, ctx: &eframe::egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after_secs(1.0);

        if let Some(load) = self.last_image_load {
            if load.elapsed() >= Duration::from_secs(30) {
                self.last_image_load = Some(Instant::now());
                if let Some(manifest) = &self.manifest {
                    self.idx = (self.idx + 1) % manifest.objects.len();
                }
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.centered_and_justified(|ui| {
                if let Some(manifest) = &self.manifest {
                    let s3_uri = format!("s3://img/{}", &manifest.objects[self.idx]);
                    ui.add(Image::new(s3_uri).show_loading_spinner(false));
                } else {
                    ui.heading("Loading...");
                }
            });
        });
    }
}
