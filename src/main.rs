mod app;
mod data;
mod game;
mod render;
mod terrain;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1440.0, 880.0])
            .with_min_inner_size([1020.0, 640.0])
            .with_title("westgod"),
        ..Default::default()
    };
    let res = eframe::run_native(
        "westgod",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    );
    if let Err(err) = &res {
        eprintln!("Не удалось запустить игру: {err}");
    }
    res
}
