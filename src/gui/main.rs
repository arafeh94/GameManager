#![windows_subsystem = "windows"]
mod app;
mod frame;
mod theme;
mod work;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if let (Some("--watch"), Some(id)) = (a.get(1).map(String::as_str), a.get(2)) {
        return work::run_watcher(id, a.get(3).map(String::as_str));
    }
    if let (Some("--cheat"), Some(id)) = (a.get(1).map(String::as_str), a.get(2)) {
        return work::run_cheat(id);
    }
    let icon = image::load_from_memory(include_bytes!("../../assets/app.png")).unwrap().to_rgba8();
    let icon = eframe::egui::IconData { width: icon.width(), height: icon.height(), rgba: icon.into_raw() };
    let mut view = eframe::egui::ViewportBuilder::default()
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([900.0, 600.0])
        .with_icon(icon);
    // For tests: a window outside the screen that never takes the focus.
    let hidden = std::env::var_os("GM_OFFSCREEN").is_some();
    if hidden {
        view = view.with_position([-6000.0, 0.0]).with_active(false).with_taskbar(false);
    }
    let options = eframe::NativeOptions {
        viewport: view,
        centered: !hidden,
        ..Default::default()
    };
    let start = std::time::Instant::now();
    let r = eframe::run_native("Game Manager", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, start)))));
    if let Err(e) = r {
        rfd::MessageDialog::new().set_title("Game Manager").set_description(e.to_string()).show();
    }
}
