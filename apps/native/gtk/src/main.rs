//! Anybase for Linux: a GTK 4 client over the shared core. The database
//! worker and self-updater come from `dbm-desktop`, as in the egui app.

mod app;
mod dialogs;
mod fonts;
mod grid;
mod icons;
mod memory;
mod messages;
mod query;
mod settings;
mod sidebar;
mod state;
mod table;
mod tabs;
mod ui;

use gtk::prelude::*;

fn main() -> gtk::glib::ExitCode {
    let demo = std::env::args().any(|arg| arg == "--demo");
    // System Monitor and top show the process name, which is otherwise the
    // binary's (dbm-workbench inside the AppImage).
    let _ = std::fs::write("/proc/self/comm", "Anybase");
    fonts::prepare();
    // WM_CLASS on X11 follows the program name; match the app id (and the
    // desktop entry's StartupWMClass) rather than the binary's file name,
    // which is dbm-workbench inside the AppImage.
    gtk::glib::set_prgname(Some("io.github.joswayski.dbm"));
    // NON_UNIQUE: a second launch opens its own window, as the egui app did,
    // and the self-updater can start the new build while this one exits.
    let application = gtk::Application::builder()
        .application_id("io.github.joswayski.dbm")
        .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    application.connect_startup(|_| {
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("style.css"));
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            // The window icon, for X11 docks and taskbars that read it
            // rather than the desktop entry's icon.
            if let Some(icons) = icon_directory() {
                gtk::IconTheme::for_display(&display).add_search_path(icons);
            }
            if let Some(settings) = gtk::Settings::for_display(&display).into() {
                let settings: gtk::Settings = settings;
                settings.set_gtk_application_prefer_dark_theme(true);
            }
        }
    });
    let after_update = std::env::args_os().any(|arg| arg == "--after-update");
    application.connect_activate(move |application| {
        let app = app::App::new(application, demo);
        app.present();
        if after_update {
            app.window.present();
        }
    });
    // GTK would reject our own flags (--demo, --after-update).
    application.run_with_args::<&str>(&[])
}

/// Writes the bundled app icon into a hicolor tree in the cache directory,
/// beside the bundled fonts, and returns its root. GTK builds the X11 window
/// icon only from themed sizes, so an unthemed `dbm.png` would be ignored.
fn icon_directory() -> Option<std::path::PathBuf> {
    const ICON: &[u8] = include_bytes!("../../icons/icon.png");
    const fn fnv1a(bytes: &[u8]) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        let mut i = 0;
        while i < bytes.len() {
            hash ^= bytes[i] as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            i += 1;
        }
        hash
    }
    let root = fonts::cache_directory()?.join("icons");
    let directory = root.join("hicolor/512x512/apps");
    let path = directory.join("dbm.png");
    let stamp = directory.join(".dbm.png.stamp");
    let expected_stamp = format!("{:016x}", fnv1a(ICON));
    let up_to_date = std::fs::read_to_string(&stamp).ok().as_deref() == Some(&expected_stamp)
        && std::fs::metadata(&path)
            .map(|m| m.len() == ICON.len() as u64)
            .unwrap_or(false);
    if !up_to_date && std::fs::read(&path).ok().as_deref() != Some(ICON) {
        std::fs::create_dir_all(&directory).ok()?;
        let staged = directory.join(format!("dbm.{}.png.tmp", std::process::id()));
        if std::fs::write(&staged, ICON).is_err() {
            let _ = std::fs::remove_file(&staged);
            return None;
        }
        if std::fs::rename(&staged, &path).is_err() {
            let _ = std::fs::remove_file(&staged);
            return None;
        }
    }
    if !up_to_date {
        let _ = std::fs::write(&stamp, expected_stamp);
    }
    Some(root)
}
