use adw::prelude::*;
use gtk::gio;
use std::path::PathBuf;

fn main() -> gtk::glib::ExitCode {
    let app = adw::Application::builder().application_id("io.github.andrew.Realce")
        .flags(gio::ApplicationFlags::HANDLES_OPEN).build();
    app.connect_activate(|app| realce::ui::build(app, None));
    app.connect_open(|app, files, _| {
        let path: Option<PathBuf> = files.first().and_then(|f| f.path());
        realce::ui::build(app, path);
    });
    app.run()
}
