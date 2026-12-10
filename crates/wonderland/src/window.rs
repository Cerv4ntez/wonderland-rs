//! The game window: picture and story text, with the compass and item
//! lists in a sidebar, as in the Magnetic Windows layout.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use wl_data::icon;
use wl_vm::{Direction, Window as Panel};

use crate::draw::{self, Surface};
use crate::game::{Game, Item, LineKind, Update, Wait};
use crate::music::Player;
use crate::settings::{self, Settings};
use crate::{hints, links, map, restore, saves};

pub struct Ui {
    pub window: adw::ApplicationWindow,
    title: adw::WindowTitle,
    toasts: adw::ToastOverlay,
    split: adw::OverlaySplitView,
    picture_area: gtk::DrawingArea,
    picture: Rc<RefCell<Option<Surface>>>,
    smooth: Rc<std::cell::Cell<bool>>,
    text: gtk::TextView,
    /// While set, the story text stays scrolled to its very end.
    follow: Rc<std::cell::Cell<bool>>,
    entry: gtk::Entry,
    undo: gtk::Button,
    score: gtk::Label,
    compass: Vec<(Direction, gtk::Button)>,
    carried: gtk::ListBox,
    worn: gtk::ListBox,
    here: gtk::ListBox,
    here_title: gtk::Label,
}

pub struct App {
    pub ui: Ui,
    pub game: Game,
    waiting: Wait,
    pumping: bool,
    /// Debugging: commands to type by themselves (WONDERLAND_SCRIPT,
    /// separated by `;`; `#map` opens the map), then save a picture of
    /// the window to WONDERLAND_SNAPSHOT and quit.
    script: std::collections::VecDeque<String>,
    /// Hints revealed so far, per topic.
    revealed: hints::Revealed,
    settings: Rc<RefCell<Settings>>,
    /// Opened when the first score is to play.
    music: Option<Player>,
    music_tried: bool,
    /// Counts pictures shown, so an old animation's timer knows to stop.
    picture_serial: u64,
    /// Commands typed, oldest first, and where Up/Down has got to.
    history: Vec<String>,
    history_pos: Option<usize>,
    /// What was in the entry before browsing the history.
    draft: String,
    /// Where this turn's text starts, as a char offset in the story text.
    turn_start: i32,
    /// Where the text of the turn that reached this room starts: links
    /// are kept from there on.
    room_start: i32,
    /// Clickable words and what they do.
    targets: Rc<RefCell<links::Targets>>,
    last_score: Option<u16>,
}

pub type Shared = Rc<RefCell<App>>;

const COMPASS: [(Direction, &str, i32, i32); 12] = [
    (Direction::NorthWest, "NW", 0, 0),
    (Direction::North, "N", 1, 0),
    (Direction::NorthEast, "NE", 2, 0),
    (Direction::West, "W", 0, 1),
    (Direction::East, "E", 2, 1),
    (Direction::SouthWest, "SW", 0, 2),
    (Direction::South, "S", 1, 2),
    (Direction::SouthEast, "SE", 2, 2),
    (Direction::Up, "Up", 3, 0),
    (Direction::Down, "Down", 3, 2),
    (Direction::In, "In", 3, 1),
    (Direction::Out, "Out", 1, 1),
];

fn direction_name(d: Direction) -> &'static str {
    match d {
        Direction::North => "Go north",
        Direction::NorthEast => "Go northeast",
        Direction::East => "Go east",
        Direction::SouthEast => "Go southeast",
        Direction::South => "Go south",
        Direction::SouthWest => "Go southwest",
        Direction::West => "Go west",
        Direction::NorthWest => "Go northwest",
        Direction::Up => "Go up",
        Direction::Down => "Go down",
        Direction::In => "Go in",
        Direction::Out => "Go out",
        Direction::Other(_) => "",
    }
}

pub fn build(app: &adw::Application, game: Game) -> Shared {
    let ui = build_ui(app);
    let script = std::env::var("WONDERLAND_SCRIPT")
        .map(|s| {
            s.split(';')
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let shared = Rc::new(RefCell::new(App {
        ui,
        game,
        waiting: Wait::Busy,
        pumping: false,
        script,
        revealed: Default::default(),
        settings: Rc::new(RefCell::new(Settings::load())),
        music: None,
        music_tried: false,
        picture_serial: 0,
        history: Vec::new(),
        history_pos: None,
        draft: String::new(),
        turn_start: 0,
        room_start: 0,
        targets: Default::default(),
        last_score: None,
    }));
    {
        let mut a = shared.borrow_mut();
        let (smooth, verbose) = {
            let s = a.settings.borrow();
            (s.smooth_pictures, s.verbose)
        };
        a.ui.smooth.set(smooth);
        a.game.verbose = verbose;
        let set = picture_set(&a.settings.borrow());
        a.game.set_picture_set(set);
        // Test runs (WONDERLAND_SCRIPT) keep away from the player's saves
        // unless given a folder of their own.
        let dir = match std::env::var_os("WONDERLAND_SAVES") {
            Some(d) => Some(PathBuf::from(d)),
            None if a.script.is_empty() => Some(saves::folder()),
            None => None,
        };
        a.game.resume = dir.as_deref().and_then(saves::latest);
        a.game.saves = dir;
    }
    connect(&shared);
    shared.borrow().ui.window.present();
    pump(&shared);
    shared
}

fn build_ui(app: &adw::Application) -> Ui {
    // ---- header bar
    let title = adw::WindowTitle::new("Wonderland", "");
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&title));

    let undo = gtk::Button::from_icon_name("edit-undo-symbolic");
    undo.set_tooltip_text(Some("Take Back the Last Move (Ctrl+Z)"));
    undo.set_action_name(Some("win.undo"));
    header.pack_start(&undo);

    let score = gtk::Label::builder().margin_start(6).build();
    score.add_css_class("score");
    score.add_css_class("numeric");
    header.pack_start(&score);

    let menu = gio::Menu::new();
    let section = gio::Menu::new();
    section.append(Some("_Save Game…"), Some("win.save"));
    section.append(Some("_Restore Game…"), Some("win.restore"));
    section.append(Some("Restart"), Some("win.restart"));
    menu.append_section(None, &section);
    let section = gio::Menu::new();
    section.append(Some("_Preferences"), Some("win.preferences"));
    section.append(Some("_About Wonderland"), Some("app.about"));
    menu.append_section(None, &section);
    let menu_button = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&menu)
        .primary(true)
        .build();
    menu_button.set_tooltip_text(Some("Main Menu"));
    header.pack_end(&menu_button);

    let sidebar_toggle = gtk::ToggleButton::builder()
        .icon_name("view-dual-symbolic")
        .active(true)
        .build();
    sidebar_toggle.set_tooltip_text(Some("Compass and Items (F9)"));
    header.pack_end(&sidebar_toggle);

    let map_button = gtk::Button::from_icon_name("mark-location-symbolic");
    map_button.set_tooltip_text(Some("Map (Ctrl+M)"));
    map_button.set_action_name(Some("win.map"));
    header.pack_end(&map_button);

    let hints_button = gtk::Button::from_icon_name("help-browser-symbolic");
    hints_button.set_tooltip_text(Some("Hints (F1)"));
    hints_button.set_action_name(Some("win.hints"));
    header.pack_end(&hints_button);

    // ---- picture
    let picture: Rc<RefCell<Option<Surface>>> = Rc::new(RefCell::new(None));
    let smooth = Rc::new(std::cell::Cell::new(false));
    let picture_area = gtk::DrawingArea::builder()
        .content_height(240)
        .vexpand(true)
        .hexpand(true)
        .build();
    picture_area.add_css_class("picture-frame");
    {
        let (picture, smooth) = (picture.clone(), smooth.clone());
        picture_area.set_draw_func(move |_, cr, w, h| {
            cr.set_source_rgb(0.07, 0.07, 0.08);
            let _ = cr.paint();
            if let Some(s) = picture.borrow().as_ref() {
                s.draw_fit(cr, w as f64, h as f64, smooth.get());
            }
        });
    }

    // ---- story text
    let text = gtk::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk::WrapMode::WordChar)
        .left_margin(24)
        .right_margin(24)
        .top_margin(18)
        .bottom_margin(18)
        .pixels_below_lines(10)
        .pixels_inside_wrap(3)
        .build();
    text.add_css_class("story");
    let buffer = text.buffer();
    let tags = buffer.tag_table();
    tags.add(
        &gtk::TextTag::builder()
            .name("heading")
            .weight(700)
            .scale(1.3)
            .pixels_above_lines(14)
            .build(),
    );
    tags.add(
        &gtk::TextTag::builder()
            .name("command")
            .foreground("#3584e4")
            .weight(600)
            .pixels_above_lines(10)
            .build(),
    );
    tags.add(
        &gtk::TextTag::builder()
            .name("note")
            .style(gtk::pango::Style::Italic)
            .foreground("#9a9996")
            .build(),
    );
    buffer.create_mark(Some("end"), &buffer.end_iter(), false);

    let clamp = adw::ClampScrollable::builder()
        .maximum_size(820)
        .tightening_threshold(600)
        .child(&text)
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&clamp)
        .build();
    let follow = stick_to_end(&scroller, &text);

    let entry = gtk::Entry::builder()
        .placeholder_text("What will you do now?")
        .primary_icon_name("go-next-symbolic")
        .hexpand(true)
        .build();
    entry.add_css_class("command-entry");
    let entry_clamp = adw::Clamp::builder()
        .maximum_size(820)
        .tightening_threshold(600)
        .margin_start(18)
        .margin_end(18)
        .margin_top(8)
        .margin_bottom(12)
        .child(&entry)
        .build();

    let story_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    story_box.append(&scroller);
    story_box.append(&entry_clamp);

    let paned = gtk::Paned::builder()
        .orientation(gtk::Orientation::Vertical)
        .start_child(&picture_area)
        .end_child(&story_box)
        .resize_start_child(true)
        .shrink_start_child(true)
        .shrink_end_child(false)
        .position(330)
        .wide_handle(true)
        .build();

    // ---- sidebar: compass and items
    let sidebar_box = gtk::Box::new(gtk::Orientation::Vertical, 18);
    sidebar_box.set_margin_top(12);
    sidebar_box.set_margin_bottom(18);
    sidebar_box.set_margin_start(12);
    sidebar_box.set_margin_end(12);

    let compass_grid = gtk::Grid::builder()
        .row_spacing(6)
        .column_spacing(6)
        .halign(gtk::Align::Center)
        .build();
    let mut compass = Vec::new();
    for (dir, label, col, row) in COMPASS {
        let b = gtk::Button::with_label(label);
        b.set_size_request(if col == 3 { 64 } else { 52 }, 44);
        b.set_tooltip_text(Some(direction_name(dir)));
        b.set_sensitive(false);
        b.set_action_name(Some("win.command"));
        b.set_action_target_value(Some(&dir.command().to_variant()));
        if col == 3 {
            b.set_margin_start(10);
        }
        compass_grid.attach(&b, col, row, 1, 1);
        compass.push((dir, b));
    }
    sidebar_box.append(&section_label("Exits"));
    sidebar_box.append(&compass_grid);

    let carried = item_list("You are not carrying anything.");
    let worn = item_list("You are not wearing anything.");
    let here = item_list("There is nothing of note here.");
    let here_title = section_label("Here");
    sidebar_box.append(&section_label("Carrying"));
    sidebar_box.append(&carried);
    sidebar_box.append(&section_label("Wearing"));
    sidebar_box.append(&worn);
    sidebar_box.append(&here_title);
    sidebar_box.append(&here);

    let sidebar_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&sidebar_box)
        .build();
    let split = adw::OverlaySplitView::builder()
        .sidebar(&sidebar_scroll)
        .content(&paned)
        .sidebar_position(gtk::PackType::End)
        .min_sidebar_width(300.0)
        .max_sidebar_width(360.0)
        .build();
    sidebar_toggle
        .bind_property("active", &split, "show-sidebar")
        .bidirectional()
        .build();

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&split));
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&toolbar));

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Wonderland")
        .default_width(1240)
        .default_height(860)
        .width_request(360)
        .height_request(420)
        .content(&toasts)
        .build();

    let bp = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 860sp").unwrap());
    bp.add_setter(&split, "collapsed", Some(&true.to_value()));
    bp.add_setter(&sidebar_toggle, "active", Some(&false.to_value()));
    window.add_breakpoint(bp);

    Ui {
        window,
        title,
        toasts,
        split,
        picture_area,
        picture,
        smooth,
        text,
        follow,
        entry,
        undo,
        score,
        compass,
        carried,
        worn,
        here,
        here_title,
    }
}

fn section_label(text: &str) -> gtk::Label {
    let l = gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .margin_start(6)
        .build();
    l.add_css_class("heading");
    l.add_css_class("dim-label");
    l
}

fn item_list(empty: &str) -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    let placeholder = gtk::Label::builder()
        .label(empty)
        .wrap(true)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    placeholder.add_css_class("dim-label");
    list.set_placeholder(Some(&placeholder));
    list
}

// ----------------------------------------------------------------------
// Actions and signals

fn connect(shared: &Shared) {
    let app = shared.borrow();
    let ui = &app.ui;
    let window = &ui.window;

    let s = shared.clone();
    ui.entry.connect_activate(move |entry| {
        let line = entry.text().to_string();
        entry.set_text("");
        remember(&s, &line);
        send(&s, &line);
    });

    // Up and Down step through the commands typed so far, as in a terminal.
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let s = shared.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        let back = match key {
            gtk::gdk::Key::Up | gtk::gdk::Key::KP_Up => true,
            gtk::gdk::Key::Down | gtk::gdk::Key::KP_Down => false,
            _ => return glib::Propagation::Proceed,
        };
        browse_history(&s, back);
        glib::Propagation::Stop
    });
    ui.entry.add_controller(keys);

    let s = shared.clone();
    let m = shared.clone();
    links::setup(
        &ui.text,
        app.targets.clone(),
        move |cmd| {
            let s = s.clone();
            // Not from inside the click handler: sending borrows the app.
            glib::idle_add_local_once(move || send(&s, &cmd));
        },
        move |cmd| link_menu(&m, cmd),
    );

    let command = gio::SimpleAction::new("command", Some(glib::VariantTy::STRING));
    let s = shared.clone();
    command.connect_activate(move |_, p| {
        if let Some(line) = p.and_then(|p| p.get::<String>()) {
            send(&s, &line);
        }
    });
    window.add_action(&command);

    let undo = gio::SimpleAction::new("undo", None);
    let s = shared.clone();
    undo.connect_activate(move |_, _| {
        let mut out = Vec::new();
        {
            let mut a = s.borrow_mut();
            if a.waiting != Wait::Input {
                return;
            }
            a.game.undo(&mut out);
            a.waiting = Wait::Busy;
        }
        apply(&s, out);
        pump(&s);
    });
    window.add_action(&undo);

    for (name, cmd) in [
        ("save", "save"),
        ("restore", "restore"),
        ("restart", "restart"),
    ] {
        let a = gio::SimpleAction::new(name, None);
        let s = shared.clone();
        a.connect_activate(move |_, _| send(&s, cmd));
        window.add_action(&a);
    }

    let hints_action = gio::SimpleAction::new("hints", None);
    let s = shared.clone();
    hints_action.connect_activate(move |_, _| show_hints(&s));
    window.add_action(&hints_action);

    let prefs = gio::SimpleAction::new("preferences", None);
    let s = shared.clone();
    prefs.connect_activate(move |_, _| show_preferences(&s));
    window.add_action(&prefs);

    let map_action = gio::SimpleAction::new("map", None);
    let s = shared.clone();
    map_action.connect_activate(move |_, _| show_map(&s));
    window.add_action(&map_action);

    let toggle = gio::SimpleAction::new("toggle-sidebar", None);
    let split = ui.split.clone();
    toggle.connect_activate(move |_, _| split.set_show_sidebar(!split.shows_sidebar()));
    window.add_action(&toggle);

    if let Some(gtk_app) = window.application() {
        gtk_app.set_accels_for_action("win.undo", &["<Ctrl>z"]);
        gtk_app.set_accels_for_action("win.save", &["<Ctrl>s"]);
        gtk_app.set_accels_for_action("win.restore", &["<Ctrl>o"]);
        gtk_app.set_accels_for_action("win.map", &["<Ctrl>m"]);
        gtk_app.set_accels_for_action("win.hints", &["F1"]);
        gtk_app.set_accels_for_action("win.preferences", &["<Ctrl>comma"]);
        gtk_app.set_accels_for_action("win.toggle-sidebar", &["F9"]);
    }
}

/// Send a command typed or clicked by the player.
fn send(shared: &Shared, line: &str) {
    let line = line.trim();
    let mut out = Vec::new();
    {
        let mut a = shared.borrow_mut();
        if a.waiting != Wait::Input {
            return;
        }
        a.turn_start = a.ui.text.buffer().end_iter().offset();
        a.game.send(line, &mut out);
        a.waiting = Wait::Busy;
        a.ui.entry.set_sensitive(false);
    }
    apply(shared, out);
    pump(shared);
}

/// Run the story in main-loop slices until it waits for something.
fn pump(shared: &Shared) {
    if shared.borrow().pumping {
        return;
    }
    shared.borrow_mut().pumping = true;
    let s = shared.clone();
    glib::idle_add_local(move || {
        let mut out = Vec::new();
        let wait = s.borrow_mut().game.pump(&mut out);
        apply(&s, out);
        if wait == Wait::Busy {
            return glib::ControlFlow::Continue;
        }
        s.borrow_mut().pumping = false;
        s.borrow_mut().waiting = wait.clone();
        match wait {
            Wait::Input => {
                {
                    let a = s.borrow();
                    a.ui.entry.set_sensitive(true);
                    a.ui.entry.grab_focus();
                    a.ui.undo.set_sensitive(true);
                }
                update_links(&s);
                update_score(&s);
                run_script(&s);
            }
            Wait::Save(bytes) => save_game(&s, bytes),
            Wait::Load(_) => restore_game(&s),
            Wait::Ended => {
                let a = s.borrow();
                a.ui.entry.set_sensitive(false);
                add_line(&a.ui, "The story has ended.", LineKind::Note);
            }
            Wait::Failed(f) => {
                let a = s.borrow();
                a.ui.entry.set_sensitive(false);
                add_line(
                    &a.ui,
                    &format!("The story engine stopped: {f}"),
                    LineKind::Note,
                );
            }
            Wait::Busy => {}
        }
        glib::ControlFlow::Break
    });
}

/// Show what the story produced.
fn apply(shared: &Shared, updates: Vec<Update>) {
    let mut location = false;
    let mut items = false;
    for u in updates {
        match u {
            Update::Line(t, kind) => add_line(&shared.borrow().ui, &t, kind),
            Update::Picture(p) => show_picture(shared, p),
            Update::Location => location = true,
            Update::Items => items = true,
            Update::OpenWindow(w) => match w {
                Panel::Map => show_map(shared),
                Panel::Hints => show_hints(shared),
                Panel::CarriedItems | Panel::RoomItems | Panel::Compass => {
                    shared.borrow().ui.split.set_show_sidebar(true)
                }
                Panel::Other(_) => {}
            },
            Update::Music(name) => play_music(shared, name.as_deref()),
            Update::Restarted => {
                let mut a = shared.borrow_mut();
                a.turn_start = 0;
                a.room_start = 0;
                a.ui.text.buffer().set_text("");
            }
            Update::Resumed(save) => {
                {
                    let mut a = shared.borrow_mut();
                    a.turn_start = 0;
                    a.room_start = 0;
                    a.ui.text.buffer().set_text("");
                }
                let when = glib::DateTime::from_unix_local(save.time)
                    .ok()
                    .and_then(|t| {
                        let clock = t.format("%H:%M").ok()?;
                        Some(format!("{}, {clock}", restore::date(&t, false)))
                    })
                    .unwrap_or_default();
                add_line(
                    &shared.borrow().ui,
                    &format!("Your game goes on from where it was saved, {when}."),
                    LineKind::Note,
                );
            }
        }
    }
    if location {
        {
            let mut a = shared.borrow_mut();
            a.room_start = a.turn_start;
        }
        update_location(&shared.borrow());
    }
    if items {
        update_items(shared);
    }
}

fn add_line(ui: &Ui, text: &str, kind: LineKind) {
    let buffer = ui.text.buffer();
    let mut end = buffer.end_iter();
    if end.offset() > 0 {
        buffer.insert(&mut end, "\n");
    }
    let tag = match kind {
        LineKind::Normal => None,
        LineKind::Heading => Some("heading"),
        LineKind::Command => Some("command"),
        LineKind::Note => Some("note"),
    };
    let shown = if kind == LineKind::Command {
        format!("› {text}")
    } else {
        text.to_string()
    };
    match tag {
        Some(t) => buffer.insert_with_tags_by_name(&mut end, &shown, &[t]),
        None => buffer.insert(&mut end, &shown),
    }
    if kind == LineKind::Heading {
        ui.title.set_subtitle(text);
    }
    // New text: back to the end, even if the player had scrolled up.
    ui.follow.set(true);
    let adj = ui.text.vadjustment();
    if let Some(adj) = adj {
        adj.set_value(adj.upper() - adj.page_size());
    }
}

fn update_location(app: &App) {
    let exits = &app.game.exits;
    for (dir, button) in &app.ui.compass {
        button.set_sensitive(
            exits
                .iter()
                .any(|e| e.direction == *dir && !duplicate(e, exits)),
        );
    }
}

/// The story offers "in" and "out" almost everywhere, as other names for
/// one of the room's ordinary exits ("in" from the river bank is the
/// same as east). Those are left off the compass; an "in" or "out" that
/// leads somewhere no other exit does is kept.
fn duplicate(exit: &wl_vm::Exit, exits: &[wl_vm::Exit]) -> bool {
    matches!(exit.direction, Direction::In | Direction::Out)
        && exits
            .iter()
            .any(|o| !matches!(o.direction, Direction::In | Direction::Out) && o.room == exit.room)
}

fn update_items(shared: &Shared) {
    let a = shared.borrow();
    let archive = a.game.archive.clone();
    fill(
        &a.ui.carried,
        &a.game.carried(),
        &archive,
        &[("Examine", "examine"), ("Drop", "drop"), ("Wear", "wear")],
    );
    fill(
        &a.ui.worn,
        &a.game.worn(),
        &archive,
        &[("Examine", "examine"), ("Take Off", "remove")],
    );
    fill(
        &a.ui.here,
        &a.game.here(),
        &archive,
        &[
            ("Examine", "examine"),
            ("Take", "get"),
            ("Talk To", "talk to"),
        ],
    );
    let title = if a.game.room_title.is_empty() {
        "Here".to_string()
    } else {
        a.game.room_title.clone()
    };
    a.ui.here_title.set_label(&title);
}

fn fill(list: &gtk::ListBox, items: &[Item], archive: &wl_data::Archive, verbs: &[(&str, &str)]) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    for item in items {
        let name = item.name.clone();
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&capitalise(&name)))
            .activatable(true)
            .build();
        row.set_action_name(Some("win.command"));
        row.set_action_target_value(Some(&format!("examine {name}").to_variant()));
        row.set_tooltip_text(Some(&format!("Examine the {name}")));

        let area = gtk::DrawingArea::builder()
            .content_width(36)
            .content_height(36)
            .valign(gtk::Align::Center)
            .build();
        let icon = icon::object_icon(archive, item.id);
        if icon.is_none() {
            // A few things have no icon of their own: show a neutral one.
            area.set_draw_func(|area, cr, w, h| {
                let (w, h) = (w as f64, h as f64);
                let s = w.min(h) * 0.6;
                let c = area.color();
                cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, 0.45);
                cr.set_line_width(2.0);
                cr.rectangle(
                    ((w - s) / 2.0).round() + 1.0,
                    ((h - s) / 2.0).round() + 1.0,
                    s.round() - 2.0,
                    s.round() - 2.0,
                );
                let _ = cr.stroke();
                cr.arc(w / 2.0, h / 2.0, s / 8.0, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
            });
        }
        if let Some(b) = icon {
            let b = draw::unframed(&b);
            area.set_draw_func(move |area, cr, w, h| {
                let scale = ((w.min(h) as f64) / b.width.max(b.height) as f64)
                    .floor()
                    .max(1.0);
                let x = (w as f64 - b.width as f64 * scale) / 2.0;
                let y = (h as f64 - b.height as f64 * scale) / 2.0;
                draw::bitmap(cr, &b, x.round(), y.round(), scale, &area.color());
            });
        }
        row.add_prefix(&area);

        let menu = gio::Menu::new();
        for (label, verb) in verbs {
            let mi = gio::MenuItem::new(Some(label), None);
            mi.set_action_and_target_value(
                Some("win.command"),
                Some(&format!("{verb} {name}").to_variant()),
            );
            menu.append_item(&mi);
        }
        let more = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .menu_model(&menu)
            .valign(gtk::Align::Center)
            .build();
        more.add_css_class("flat");
        more.set_tooltip_text(Some("Actions"));
        row.add_suffix(&more);
        list.append(&row);
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn toast(ui: &Ui, text: &str) {
    ui.toasts.add_toast(adw::Toast::new(text));
}

fn show_hints(shared: &Shared) {
    let a = shared.borrow();
    match &a.game.hints {
        Some(h) => hints::show(&a.ui.window, h.clone(), a.revealed.clone()),
        None => toast(&a.ui, "The hints could not be read."),
    }
}

fn show_map(shared: &Shared) {
    let mut a = shared.borrow_mut();
    let ask = a.waiting == Wait::Input;
    let visited = a.game.visited.clone();
    let names = a.game.room_names(&visited, ask);
    match &a.game.map {
        Some(m) => map::show(
            &a.ui.window,
            m.clone(),
            a.game.archive.clone(),
            &visited,
            &names,
            a.game.room,
        ),
        None => toast(&a.ui, "The map data could not be read."),
    }
}

// ----------------------------------------------------------------------
// Saving and restoring

/// The story saves: into the timeline of saves.
fn save_game(shared: &Shared, bytes: Vec<u8>) {
    let ok = {
        let a = shared.borrow();
        let save = a.game.snapshot(saves::Kind::Manual, Some(bytes));
        match (&a.game.saves, save) {
            (Some(dir), Some(save)) => saves::store(dir, &save)
                .map_err(|e| toast(&a.ui, &e))
                .is_ok(),
            _ => false,
        }
    };
    if ok {
        toast(&shared.borrow().ui, "Game saved");
    }
    shared.borrow_mut().game.save_done(ok);
    shared.borrow_mut().waiting = Wait::Busy;
    pump(shared);
}

/// The story asks for a saved game: offer the timeline of saves.
fn restore_game(shared: &Shared) {
    let (window, shown) = {
        let mut a = shared.borrow_mut();
        let entries = a.game.saves.as_deref().map(saves::list).unwrap_or_default();
        let shown: Vec<restore::Shown> = entries
            .into_iter()
            .map(|entry| restore::Shown {
                picture: a
                    .game
                    .save_picture(&entry.save)
                    .and_then(|p| Surface::from_picture(&p)),
                entry,
            })
            .collect();
        (a.ui.window.clone(), shown)
    };
    let s = shared.clone();
    restore::show(&window, shown, move |save| {
        let picked = save.is_some();
        let ok = s.borrow_mut().game.restore(save.as_ref());
        if picked && !ok {
            toast(&s.borrow().ui, "That is not a saved game of this story.");
        }
        s.borrow_mut().waiting = Wait::Busy;
        // Not from inside the dialog's handler.
        let s = s.clone();
        glib::idle_add_local_once(move || pump(&s));
    });
    if std::env::var_os("WONDERLAND_SNAPSHOT").is_some() {
        run_script(shared);
    }
}

// ----------------------------------------------------------------------
// Debugging aids

/// Keep `scroller` at the end of `text` while the returned flag is set.
///
/// The text view lays out new text a little at a time, so its height keeps
/// growing for a while after text is added: scroll down whenever it does.
/// Scrolling up by hand clears the flag; scrolling back to the end, or new
/// text, sets it again.
fn stick_to_end(scroller: &gtk::ScrolledWindow, text: &gtk::TextView) -> Rc<std::cell::Cell<bool>> {
    let follow = Rc::new(std::cell::Cell::new(true));
    let adj = scroller.vadjustment();
    let to_end = |adj: &gtk::Adjustment| {
        let end = adj.upper() - adj.page_size();
        if adj.value() < end {
            adj.set_value(end);
        }
    };
    {
        let follow = follow.clone();
        adj.connect_upper_notify(move |adj| {
            if follow.get() {
                to_end(adj)
            }
        });
    }
    {
        let follow = follow.clone();
        adj.connect_page_size_notify(move |adj| {
            if follow.get() {
                to_end(adj)
            }
        });
    }
    {
        let follow = follow.clone();
        adj.connect_value_changed(move |adj| {
            let at_end = adj.value() >= adj.upper() - adj.page_size() - 1.0;
            if follow.get() && !at_end {
                // Moved by the text view itself, not by the player.
                to_end(adj);
            } else if at_end {
                follow.set(true);
            }
        });
    }

    // The player scrolling up: wheel or touchpad, scrollbar, keys.
    let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let follow = follow.clone();
        wheel.connect_scroll(move |_, _, dy| {
            if dy < 0.0 {
                follow.set(false);
            }
            glib::Propagation::Proceed
        });
    }
    scroller.add_controller(wheel);

    let bar = gtk::GestureClick::new();
    bar.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let follow = follow.clone();
        bar.connect_pressed(move |_, _, _, _| follow.set(false));
    }
    scroller.vscrollbar().add_controller(bar);

    let keys = gtk::EventControllerKey::new();
    {
        let follow = follow.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            use gtk::gdk::Key;
            if matches!(
                key,
                Key::Up | Key::Page_Up | Key::Home | Key::KP_Up | Key::KP_Page_Up
            ) {
                follow.set(false);
            }
            glib::Propagation::Proceed
        });
    }
    text.add_controller(keys);
    follow
}

/// Add a typed command to the history.
fn remember(shared: &Shared, line: &str) {
    let mut a = shared.borrow_mut();
    let line = line.trim();
    if !line.is_empty() && a.history.last().map(String::as_str) != Some(line) {
        a.history.push(line.to_string());
    }
    a.history_pos = None;
    a.draft.clear();
}

/// Show the previous (`back`) or next command of the history.
fn browse_history(shared: &Shared, back: bool) {
    let mut a = shared.borrow_mut();
    if a.history.is_empty() {
        return;
    }
    let pos = match (a.history_pos, back) {
        (None, true) => {
            a.draft = a.ui.entry.text().to_string();
            Some(a.history.len() - 1)
        }
        (None, false) => return,
        (Some(p), true) => Some(p.saturating_sub(1)),
        (Some(p), false) if p + 1 < a.history.len() => Some(p + 1),
        (Some(_), false) => None,
    };
    a.history_pos = pos;
    let text = match pos {
        Some(p) => a.history[p].clone(),
        None => a.draft.clone(),
    };
    a.ui.entry.set_text(&text);
    a.ui.entry.set_position(-1);
}

/// Mark what can be clicked in the text since arriving in this room: the
/// things here, carried or worn, and the ways out.
fn update_links(shared: &Shared) {
    let a = shared.borrow();
    let mut targets = links::Targets::new();
    for item in a
        .game
        .carried()
        .into_iter()
        .chain(a.game.worn())
        .chain(a.game.here())
    {
        if item
            .noun
            .chars()
            .all(|c| c.is_alphabetic() || c == '-' || c == '\'')
        {
            targets
                .entry(item.noun.to_lowercase())
                .or_insert((format!("examine {}", item.name), links::Kind::Thing));
        }
    }
    for exit in &a.game.exits {
        let cmd = exit.direction.command();
        for word in links::direction_words(cmd) {
            targets.insert(word, (cmd.to_string(), links::Kind::Thing));
        }
    }
    // Other things the text names that are at hand, such as scenery: ask
    // the story, on a copy of it.
    let buffer = a.ui.text.buffer();
    let since = buffer.text(
        &buffer.iter_at_offset(a.room_start),
        &buffer.end_iter(),
        false,
    );
    let mut tried = std::collections::HashSet::new();
    for word in since.split(|c: char| !c.is_alphabetic()) {
        let word = word.to_lowercase();
        if word.len() < 3 || targets.contains_key(&word) || !tried.insert(word.clone()) {
            continue;
        }
        if a.game.can_examine(&word) {
            targets.insert(
                word.clone(),
                (format!("examine {word}"), links::Kind::Scenery),
            );
        }
    }
    links::mark(&buffer, a.room_start, &targets);
    *a.targets.borrow_mut() = targets;
}

/// Show the score, lit up for a moment when it goes up.
/// The menu of a word in the text: what can be done to the thing it
/// names, or going the way it names. `cmd` is what clicking it does.
fn link_menu(shared: &Shared, cmd: &str) -> Option<gio::Menu> {
    let a = shared.try_borrow().ok()?;
    if a.waiting != Wait::Input {
        return None;
    }
    let menu = gio::Menu::new();
    let add = |label: &str, cmd: &str| {
        let item = gio::MenuItem::new(Some(label), None);
        item.set_action_and_target_value(Some("win.command"), Some(&cmd.to_variant()));
        menu.append_item(&item);
    };
    match cmd.strip_prefix("examine ") {
        Some(noun) => {
            add("Examine", cmd);
            for (label, cmd) in a.game.verbs_for(noun) {
                add(label, &cmd);
            }
        }
        None => add("Go There", cmd),
    }
    Some(menu)
}

fn update_score(shared: &Shared) {
    let mut a = shared.borrow_mut();
    let (score, max) = a.game.score();
    let label = a.ui.score.clone();
    label.set_label(&format!("Score {score}"));
    label.set_tooltip_text(Some(&format!("{score} points of {max}")));
    if a.last_score.is_some_and(|old| score > old) {
        label.add_css_class("accent");
        glib::timeout_add_local_once(std::time::Duration::from_secs(3), move || {
            label.remove_css_class("accent")
        });
    }
    a.last_score = Some(score);
}

/// Show a picture and start its animation, if it has one.
fn show_picture(shared: &Shared, p: Option<Rc<wl_data::Picture>>) {
    let serial = {
        let mut a = shared.borrow_mut();
        a.picture_serial += 1;
        *a.ui.picture.borrow_mut() = p.as_deref().and_then(Surface::from_picture);
        a.ui.picture_area.queue_draw();
        a.picture_serial
    };
    let Some(p) = p.filter(|p| p.animation.is_some()) else {
        return;
    };
    if !shared.borrow().settings.borrow().animations {
        return;
    }
    let anim = p.animation.as_ref().unwrap();
    let mut player = wl_data::animation::Player::new(anim, &p.name);
    let weak = Rc::downgrade(shared);
    // The original steps its animations ten times a second.
    glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
        let Some(shared) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let a = shared.borrow();
        if a.picture_serial != serial || !a.settings.borrow().animations {
            return glib::ControlFlow::Break;
        }
        let anim = p.animation.as_ref().unwrap();
        match player.tick(anim) {
            Some(frames) => {
                *a.ui.picture.borrow_mut() = Surface::from_animated(&p, &frames);
                a.ui.picture_area.queue_draw();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        }
    });
}

/// Start a score (`None`: stop), if music is on.
fn play_music(shared: &Shared, name: Option<&str>) {
    let mut a = shared.borrow_mut();
    let (on, volume) = {
        let s = a.settings.borrow();
        (s.music, s.volume)
    };
    let Some(name) = name else {
        if let Some(p) = &a.music {
            p.stop();
        }
        return;
    };
    if !on {
        return;
    }
    if a.music.is_none() && !a.music_tried {
        a.music_tried = true;
        a.music = Player::new(volume);
    }
    let a = &*a;
    if let (Some(p), Some(bytes)) = (&a.music, a.game.music_score(name)) {
        p.play(name, bytes);
    }
}

fn picture_set(s: &Settings) -> wl_data::picture::Set {
    if s.ega {
        wl_data::picture::Set::Ega
    } else {
        wl_data::picture::Set::Vga
    }
}

fn show_preferences(shared: &Shared) {
    // Find out now whether music can play, so the dialog can say so.
    let (window, settings, available) = {
        let mut a = shared.borrow_mut();
        if a.music.is_none() && !a.music_tried {
            a.music_tried = true;
            let volume = a.settings.borrow().volume;
            a.music = Player::new(volume);
        }
        (a.ui.window.clone(), a.settings.clone(), a.music.is_some())
    };
    let s = shared.clone();
    settings::show(&window, settings, available, move |new| {
        // Tell the story at once if the description mode changed.
        let switch = {
            let mut a = s.borrow_mut();
            let changed = a.game.verbose != new.verbose;
            a.game.verbose = new.verbose;
            if changed && a.waiting == Wait::Input {
                a.game
                    .send_hidden(if new.verbose { "verbose" } else { "brief" });
                a.waiting = Wait::Busy;
                a.ui.entry.set_sensitive(false);
                true
            } else {
                false
            }
        };
        if switch {
            pump(&s);
        }
        let set = picture_set(new);
        let changed = s.borrow().game.picture_set() != set;
        if changed {
            let p = s.borrow_mut().game.set_picture_set(set);
            show_picture(&s, p);
        }
        let a = s.borrow();
        if a.ui.smooth.replace(new.smooth_pictures) != new.smooth_pictures {
            a.ui.picture_area.queue_draw();
        }
        if let Some(p) = &a.music {
            p.set_volume(new.volume);
            if !new.music {
                p.stop();
            }
        }
    });
}

fn run_script(shared: &Shared) {
    let next = shared.borrow_mut().script.pop_front();
    match next {
        Some(cmd) if cmd == "#map" => {
            show_map(shared);
            run_script(shared);
        }
        Some(cmd) if cmd == "#prefs" => {
            show_preferences(shared);
            run_script(shared);
        }
        Some(cmd) if cmd.starts_with("#music ") => {
            play_music(shared, Some(cmd["#music ".len()..].trim()));
            run_script(shared);
        }
        Some(cmd) if cmd.starts_with("#menu ") => {
            let word = cmd["#menu ".len()..].trim().to_string();
            let s = shared.clone();
            // Once the text has been laid out.
            glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
                let (view, targets) = {
                    let a = s.borrow();
                    (a.ui.text.clone(), a.targets.clone())
                };
                let found = links::find(&view, &targets.borrow(), &word);
                if let Some((x, y, cmd)) = found
                    && let Some(menu) = link_menu(&s, &cmd)
                {
                    let items: Vec<String> = (0..menu.n_items())
                        .filter_map(|i| {
                            menu.item_attribute_value(i, "label", None)?.get::<String>()
                        })
                        .collect();
                    eprintln!("menu {word}: {}", items.join(", "));
                    links::popup(&view, &menu, x, y);
                }
                run_script(&s);
            });
        }
        Some(cmd) if cmd == "#hints" => {
            show_hints(shared);
            run_script(shared);
        }
        Some(cmd) => {
            let s = shared.clone();
            glib::idle_add_local_once(move || send(&s, &cmd));
        }
        None => {
            if let Ok(path) = std::env::var("WONDERLAND_SNAPSHOT") {
                let window = shared.borrow().ui.window.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(800), move || {
                    snapshot(&window, &path);
                    if let Some(app) = window.application() {
                        app.quit();
                    }
                });
            }
        }
    }
}

pub fn snapshot(window: &adw::ApplicationWindow, path: &str) {
    // An open dialog (such as the map) is drawn above the content.
    let content = match window.visible_dialog() {
        Some(d) => d.upcast::<gtk::Widget>(),
        None => match window.content() {
            Some(c) => c,
            None => return,
        },
    };
    let paintable = gtk::WidgetPaintable::new(Some(&content));
    let (w, h) = (content.width() as f64, content.height() as f64);
    let snap = gtk::Snapshot::new();
    // The window background is drawn by the window, not its content.
    let dark = adw::StyleManager::default().is_dark();
    let bg = gtk::gdk::RGBA::parse(if dark { "#222226" } else { "#fafafb" }).unwrap();
    snap.append_color(&bg, &gtk::graphene::Rect::new(0.0, 0.0, w as f32, h as f32));
    paintable.snapshot(&snap, w, h);
    let Some(node) = snap.to_node() else {
        eprintln!(
            "snapshot: nothing rendered ({w}x{h}, mapped={}, drawable={})",
            content.is_mapped(),
            content.is_drawable()
        );
        return;
    };
    let Some(renderer) = window.native().and_then(|n| n.renderer()) else {
        eprintln!("snapshot: window has no renderer");
        return;
    };
    let texture = renderer.render_texture(node, None);
    if let Err(e) = texture.save_to_png(path) {
        eprintln!("snapshot failed: {e}");
    }
}
