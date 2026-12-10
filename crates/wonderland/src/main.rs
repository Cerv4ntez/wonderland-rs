//! Wonderland: a desktop front end for the 1990 Magnetic Windows release
//! of Wonderland, playing the player's own copy of the game data.
//!
//! The game folder (the one holding TWO.RSC) is taken from the command
//! line, or remembered from last time, or chosen when first started.

mod draw;
mod game;
mod hints;
mod links;
mod map;
mod music;
mod restore;
mod saves;
mod settings;
mod window;

use std::path::{Path, PathBuf};

use adw::prelude::*;
use gtk::{gio, glib};

const APP_ID: &str = "io.github.wonderland_rs.Wonderland";

fn main() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN | gio::ApplicationFlags::NON_UNIQUE)
        .build();

    app.connect_startup(|app| {
        load_css();
        use_icon();
        settings::apply_css(&settings::Settings::load());
        let about = gio::SimpleAction::new("about", None);
        let a = app.clone();
        about.connect_activate(move |_, _| show_about(&a));
        app.add_action(&about);
        app.set_accels_for_action("window.close", &["<Ctrl>w"]);
        app.set_accels_for_action("app.quit", &["<Ctrl>q"]);
        let quit = gio::SimpleAction::new("quit", None);
        let a = app.clone();
        quit.connect_activate(move |_, _| a.quit());
        app.add_action(&quit);
    });
    app.connect_activate(|app| start(app, remembered_dir()));
    app.connect_open(|app, files, _| start(app, files.first().and_then(|f| f.path())));
    app.run()
}

fn start(app: &adw::Application, dir: Option<PathBuf>) {
    match dir {
        Some(dir) => match game::Game::open(&dir) {
            Ok(g) => {
                remember_dir(&dir);
                window::build(app, g);
            }
            Err(e) => welcome(app, Some(&format!("{}: {e}", dir.display()))),
        },
        None => welcome(app, None),
    }
}

/// First start: ask for the game folder.
fn welcome(app: &adw::Application, error: Option<&str>) {
    let description = match error {
        Some(e) => format!(
            "That folder could not be used.\n<small>{}</small>",
            glib::markup_escape_text(e)
        ),
        None => "Choose the folder of your copy of the MS-DOS game, the one containing TWO.RSC."
            .to_string(),
    };
    let button = gtk::Button::builder()
        .label("Choose Game Folder…")
        .halign(gtk::Align::Center)
        .build();
    button.add_css_class("pill");
    button.add_css_class("suggested-action");
    let page = adw::StatusPage::builder()
        .icon_name("folder-open-symbolic")
        .title("Welcome to Wonderland")
        .description(description)
        .child(&button)
        .build();
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&page));
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Wonderland")
        .default_width(640)
        .default_height(520)
        .content(&toolbar)
        .build();
    let w = window.clone();
    let a = app.clone();
    button.connect_clicked(move |_| {
        let dialog = gtk::FileDialog::builder()
            .title("Choose Game Folder")
            .modal(true)
            .build();
        let (w, a) = (w.clone(), a.clone());
        dialog.select_folder(Some(&w.clone()), gio::Cancellable::NONE, move |res| {
            if let Ok(dir) = res
                && let Some(p) = dir.path()
            {
                w.close();
                start(&a, Some(p));
            }
        });
    });
    window.present();
}

fn config_file() -> PathBuf {
    glib::user_config_dir()
        .join("wonderland-rs")
        .join("game-folder")
}

fn remembered_dir() -> Option<PathBuf> {
    let p = std::fs::read_to_string(config_file()).ok()?;
    let p = PathBuf::from(p.trim());
    p.is_dir().then_some(p)
}

fn remember_dir(dir: &Path) {
    let f = config_file();
    if let Some(parent) = f.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(f, dir.to_string_lossy().as_bytes());
}

/// The app's icon, for windows and the about dialog. When run from the
/// source tree rather than installed, the icon theme is told where the
/// icons are.
fn use_icon() {
    if let Some(display) = gtk::gdk::Display::default() {
        let theme = gtk::IconTheme::for_display(&display);
        if !theme.has_icon(APP_ID) {
            let dev = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/icons");
            if std::path::Path::new(dev).is_dir() {
                theme.add_search_path(dev);
            }
        }
    }
    gtk::Window::set_default_icon_name(APP_ID);
}

fn load_css() {
    let css = gtk::CssProvider::new();
    css.load_from_string(
        "
        textview.story text { background: transparent; }
        .picture-frame { background: #121214; }
        entry.command-entry { min-height: 42px; font-size: 1.08em; }
        list.timeline { background: none; }
        list.timeline > row { padding: 0 6px; border-radius: 12px; }
        .save-picture { border-radius: 6px; }
        ",
    );
    gtk::style_context_add_provider_for_display(
        &gtk::gdk::Display::default().expect("a display"),
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

fn show_about(app: &adw::Application) {
    let about = adw::AboutDialog::builder()
        .application_name("Wonderland")
        .application_icon(APP_ID)
        .version(env!("CARGO_PKG_VERSION"))
        .comments("A modern front end for the 1990 Magnetic Windows release of Wonderland. It plays your own copy of the original game data.")
        .license_type(gtk::License::Gpl20)
        .developers(vec!["wonderland-rs contributors"])
        .build();
    about.add_credit_section(
        Some("Built on"),
        &[
            "Magnetic by Niclas Karlsson, David Kinder, Stefan Meier and Paul David Doherty https://github.com/DavidKinder/Magnetic",
            "dMagnetic by Thomas Dettbarn https://www.dettus.net/dMagnetic/",
        ],
    );
    about.add_legal_section(
        "Wonderland",
        Some("© 1990 Magnetic Scrolls"),
        gtk::License::Unknown,
        Some("The game itself is not part of this program. You need your own copy of the original data files."),
    );
    if let Some(w) = app.active_window() {
        about.present(Some(&w));
    }
}
