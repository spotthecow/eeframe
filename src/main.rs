use eframe::egui;

fn main() {
    let native_options = eframe::NativeOptions::default();
    eframe::run_native(
        "eeframe",
        native_options,
        Box::new(|cc| Ok(Box::new(EEFrame::new(cc)))),
    )
    .unwrap();
}

#[derive(Default)]
struct EEFrame {}

impl EEFrame {
    fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        Self::default()
    }
}

impl eframe::App for EEFrame {
    fn update(&mut self, ctx: &eframe::egui::Context, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ctx, |ui| ui.heading("Hello EEFrame!"));
    }
}
