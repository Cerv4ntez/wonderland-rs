//! Wonderland: a desktop front end for the 1990 Magnetic Windows release
//! of Wonderland, playing the player's own copy of the game data.
//!
//! The game folder (the one holding TWO.RSC) is taken from the command
//! line, or remembered from last time, or chosen when first started.

mod draw;
mod game;
mod hints;
mod import;
mod links;
mod map;
mod music;
mod restore;
mod saves;
mod settings;
mod window;

use std::path::PathBuf;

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
    app.connect_activate(|app| start(app, None));
    // A game folder (or joined file) named on the command line is played
    // from there, without importing it.
    app.connect_open(|app, files, _| start(app, files.first().and_then(|f| f.path())));
    app.run()
}

fn start(app: &adw::Application, path: Option<PathBuf>) {
    let path = path.unwrap_or_else(|| {
        let file = import::game_file();
        if !file.exists() {
            // Earlier versions played the game from a folder they
            // remembered: import from there.
            if let Some(dir) = old_game_folder()
                && import::import(&dir, &file).is_ok()
            {
                let _ = std::fs::remove_file(old_config_file());
            }
        }
        file
    });
    if !path.exists() {
        return welcome(app, None);
    }
    match game::Game::open(&path) {
        Ok(g) => {
            window::build(app, g);
        }
        Err(e) => welcome(app, Some(&format!("The imported game could not be read: {e}"))),
    }
}

/// First start: explain what is needed, and import the game.
fn welcome(app: &adw::Application, error: Option<&str>) {
    let intro = "This app plays Wonderland, the 1990 adventure by Magnetic Scrolls, \
                 from your own copy of the MS-DOS release (version 1.21).\n\n\
                 Import the game’s folder, the one holding TWO.RSC, or a ZIP archive \
                 of it. The files are copied into the app, so afterwards your copy \
                 can be moved or deleted.";
    let page = adw::StatusPage::builder()
        .icon_name(APP_ID)
        .title("Welcome to Wonderland")
        .description(intro)
        .build();
    let problem = gtk::Label::builder()
        .wrap(true)
        .justify(gtk::Justification::Center)
        .visible(false)
        .build();
    problem.add_css_class("error");
    let show_problem = {
        let problem = problem.clone();
        move |text: &str| {
            problem.set_label(text);
            problem.set_visible(true);
        }
    };
    if let Some(e) = error {
        show_problem(e);
    }

    let folder = gtk::Button::builder().label("Import Game Folder…").build();
    folder.add_css_class("pill");
    folder.add_css_class("suggested-action");
    let zip = gtk::Button::builder().label("Import ZIP Archive…").build();
    zip.add_css_class("pill");
    let hint = gtk::Label::new(Some("You can also drop the folder or archive here."));
    hint.add_css_class("dim-label");
    hint.add_css_class("caption");
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .halign(gtk::Align::Center)
        .build();
    column.append(&folder);
    column.append(&zip);
    column.append(&hint);
    column.append(&problem);
    page.set_child(Some(&column));

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&page));
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Wonderland")
        .default_width(640)
        .default_height(620)
        .content(&toolbar)
        .build();

    // Import from `source`, then play; or say what went wrong.
    let take = {
        let (w, a, show) = (window.clone(), app.clone(), show_problem.clone());
        std::rc::Rc::new(move |source: PathBuf| {
            match import::import(&source, &import::game_file()) {
                Ok(()) => {
                    w.close();
                    start(&a, None);
                }
                Err(e) => show(&e),
            }
        })
    };
    {
        let (w, take) = (window.clone(), take.clone());
        folder.connect_clicked(move |_| {
            let dialog = gtk::FileDialog::builder()
                .title("Import Game Folder")
                .modal(true)
                .build();
            let take = take.clone();
            dialog.select_folder(Some(&w), gio::Cancellable::NONE, move |res| {
                if let Some(p) = res.ok().and_then(|f| f.path()) {
                    take(p);
                }
            });
        });
    }
    {
        let (w, take) = (window.clone(), take.clone());
        zip.connect_clicked(move |_| {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("ZIP Archives"));
            filter.add_suffix("zip");
            filter.add_mime_type("application/zip");
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            let dialog = gtk::FileDialog::builder()
                .title("Import ZIP Archive")
                .modal(true)
                .filters(&filters)
                .build();
            let take = take.clone();
            dialog.open(Some(&w), gio::Cancellable::NONE, move |res| {
                if let Some(p) = res.ok().and_then(|f| f.path()) {
                    take(p);
                }
            });
        });
    }
    let drop = gtk::DropTarget::new(gtk::gdk::FileList::static_type(), gtk::gdk::DragAction::COPY);
    drop.connect_drop(move |_, value, _, _| {
        let path = value
            .get::<gtk::gdk::FileList>()
            .ok()
            .and_then(|l| l.files().first().and_then(|f| f.path()));
        match path {
            Some(p) => {
                let take = take.clone();
                // Not while the drop is still being handled.
                glib::idle_add_local_once(move || take(p));
                true
            }
            None => false,
        }
    });
    window.add_controller(drop);
    window.present();
    // Debugging: a picture of this page.
    if let Ok(path) = std::env::var("WONDERLAND_SNAPSHOT") {
        let w = window.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(800), move || {
            window::snapshot(&w, &path);
            if let Some(app) = w.application() {
                app.quit();
            }
        });
    }
}

/// Where earlier versions remembered the game folder.
fn old_config_file() -> PathBuf {
    glib::user_config_dir()
        .join("wonderland-rs")
        .join("game-folder")
}

fn old_game_folder() -> Option<PathBuf> {
    let p = std::fs::read_to_string(old_config_file()).ok()?;
    let p = PathBuf::from(p.trim());
    p.is_dir().then_some(p)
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
