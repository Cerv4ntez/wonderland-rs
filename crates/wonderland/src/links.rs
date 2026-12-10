//! Words in the story text that can be clicked: things that are here
//! and the directions one can go (yellow), and the room's details, its
//! scenery (blue).

use std::collections::HashMap;

use adw::prelude::*;

/// Text tag of items and ways out.
pub const TAG: &str = "link";
/// Text tag of the room's details.
pub const SCENERY_TAG: &str = "scenery";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Something in the item lists, or a way out.
    Thing,
    /// Part of the room that can be looked at.
    Scenery,
}

impl Kind {
    fn tag(self) -> &'static str {
        match self {
            Kind::Thing => TAG,
            Kind::Scenery => SCENERY_TAG,
        }
    }
}

/// What clicking a word does, and how it is shown.
pub type Targets = HashMap<String, (String, Kind)>;

/// Style the link tag and make linked words clickable; `activate` gets
/// the command of the word clicked. A right click on one shows the menu
/// `menu` makes for its command, instead of the text's own menu.
pub fn setup(
    text: &gtk::TextView,
    targets: std::rc::Rc<std::cell::RefCell<Targets>>,
    activate: impl Fn(String) + 'static,
    menu: impl Fn(&str) -> Option<gtk::gio::Menu> + 'static,
) {
    // Yellow and a light blue (not the blue of the player's commands),
    // darker on a light background so they stay readable.
    let style = adw::StyleManager::default();
    for (name, dark, light) in [
        (TAG, "#f6d32d", "#9c6e03"),
        (SCENERY_TAG, "#99c1f1", "#1a5fb4"),
    ] {
        let tag = gtk::TextTag::builder().name(name).weight(600).build();
        let colour = move |is_dark: bool| if is_dark { dark } else { light };
        tag.set_foreground(Some(colour(style.is_dark())));
        {
            let tag = tag.clone();
            style.connect_dark_notify(move |s| tag.set_foreground(Some(colour(s.is_dark()))));
        }
        text.buffer().tag_table().add(&tag);
    }

    let targets_for_menu = targets.clone();
    let click = gtk::GestureClick::builder().button(1).build();
    let view = text.clone();
    click.connect_released(move |_, n, x, y| {
        if n != 1 || view.buffer().has_selection() {
            return;
        }
        let Some(word) = word_at(&view, x, y) else {
            return;
        };
        activate(command(&targets.borrow(), &word));
    });
    text.add_controller(click);

    // Before the text view's own gesture, so its menu does not open too.
    let right = gtk::GestureClick::builder().button(3).build();
    right.set_propagation_phase(gtk::PropagationPhase::Capture);
    let view = text.clone();
    let targets_r = targets_for_menu.clone();
    right.connect_pressed(move |gesture, _, x, y| {
        let Some(word) = word_at(&view, x, y) else {
            return;
        };
        let cmd = command(&targets_r.borrow(), &word);
        let Some(model) = menu(&cmd) else {
            return;
        };
        gesture.set_state(gtk::EventSequenceState::Claimed);
        popup(&view, &model, x, y);
    });
    text.add_controller(right);

    let motion = gtk::EventControllerMotion::new();
    let view = text.clone();
    motion.connect_motion(move |_, x, y| {
        let cursor = if word_at(&view, x, y).is_some() {
            "pointer"
        } else {
            "text"
        };
        view.set_cursor_from_name(Some(cursor));
    });
    text.add_controller(motion);
}

/// Show `model` as a menu at widget point `(x, y)` of `view`.
pub fn popup(view: &gtk::TextView, model: &gtk::gio::Menu, x: f64, y: f64) {
    let popover = gtk::PopoverMenu::from_model(Some(model));
    popover.set_parent(view);
    popover.set_has_arrow(false);
    popover.set_halign(gtk::Align::Start);
    popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.connect_closed(|p| {
        let p = p.clone();
        // After the chosen item's action has run.
        gtk::glib::idle_add_local_once(move || p.unparent());
    });
    popover.popup();
}

/// Where the last linked `word` in the text is, in widget coordinates,
/// and the command it has.
pub fn find(view: &gtk::TextView, targets: &Targets, word: &str) -> Option<(f64, f64, String)> {
    let buffer = view.buffer();
    let (_, end) = buffer
        .end_iter()
        .backward_search(word, gtk::TextSearchFlags::CASE_INSENSITIVE, None)?;
    let mut start = end;
    start.backward_chars(word.chars().count() as i32);
    let rect = view.iter_location(&start);
    let (x, y) = view.buffer_to_window_coords(gtk::TextWindowType::Widget, rect.x(), rect.y());
    let cmd = target(targets, word)?.0.clone();
    Some((x as f64 + 4.0, y as f64 + rect.height() as f64, cmd))
}

/// What clicking `word` does. A word linked earlier, in a room left since,
/// may no longer be among the targets: it still names a way or a thing.
fn command(targets: &Targets, word: &str) -> String {
    if let Some((cmd, _)) = target(targets, word) {
        return cmd.clone();
    }
    let word = word.to_lowercase();
    for cmd in ["n", "ne", "e", "se", "s", "sw", "w", "nw"] {
        if direction_words(cmd).contains(&word) {
            return cmd.to_string();
        }
    }
    format!("examine {word}")
}

/// What `word` does, also when it is a plural ("trees").
fn target<'a>(targets: &'a Targets, word: &str) -> Option<&'a (String, Kind)> {
    let word = word.to_lowercase();
    targets.get(&word).or_else(|| {
        let stem = word
            .strip_suffix("es")
            .filter(|s| s.ends_with(['s', 'x', 'h']));
        stem.or_else(|| word.strip_suffix('s'))
            .and_then(|s| targets.get(s))
    })
}

/// The linked word under widget point `(x, y)`.
fn word_at(view: &gtk::TextView, x: f64, y: f64) -> Option<String> {
    let (bx, by) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
    let iter = view.iter_at_location(bx, by)?;
    let table = view.buffer().tag_table();
    let tag = [TAG, SCENERY_TAG]
        .iter()
        .filter_map(|t| table.lookup(t))
        .find(|t| iter.has_tag(t))?;
    let mut start = iter;
    if !start.starts_tag(Some(&tag)) {
        start.backward_to_tag_toggle(Some(&tag));
    }
    let mut end = iter;
    end.forward_to_tag_toggle(Some(&tag));
    Some(start.text(&end).to_string())
}

/// Mark the words of `targets` in the text from char offset `from`
/// on, leaving out headings and the player's own commands. Links there
/// are made afresh (what is at hand changes); links in earlier text stay
/// as they were.
pub fn mark(buffer: &gtk::TextBuffer, from: i32, targets: &Targets) {
    for name in [TAG, SCENERY_TAG] {
        if let Some(tag) = buffer.tag_table().lookup(name) {
            buffer.remove_tag(&tag, &buffer.iter_at_offset(from), &buffer.end_iter());
        }
    }
    let skip: Vec<gtk::TextTag> = ["command", "heading"]
        .iter()
        .filter_map(|t| buffer.tag_table().lookup(t))
        .collect();
    let start = buffer.iter_at_offset(from);
    let text = buffer.text(&start, &buffer.end_iter(), false);
    let mut word_start: Option<i32> = None;
    let check = |s: i32, e: i32| {
        let a = buffer.iter_at_offset(s);
        if skip.iter().any(|t| a.has_tag(t)) {
            return;
        }
        let b = buffer.iter_at_offset(e);
        if let Some((_, kind)) = target(targets, &a.text(&b)) {
            buffer.apply_tag_by_name(kind.tag(), &a, &b);
        }
    };
    for (at, c) in (from..).zip(text.chars().chain(std::iter::once(' '))) {
        if c.is_alphabetic() || c == '-' || c == '\'' {
            word_start.get_or_insert(at);
        } else if let Some(s) = word_start.take() {
            check(s, at);
        }
    }
}

/// Words for each compass direction, as the story writes them.
pub fn direction_words(command: &str) -> Vec<String> {
    let name = match command {
        "n" => "north",
        "ne" => "north-east",
        "e" => "east",
        "se" => "south-east",
        "s" => "south",
        "sw" => "south-west",
        "w" => "west",
        "nw" => "north-west",
        _ => return Vec::new(),
    };
    // "south-west", "southwest", "southwards", "south-westerly", …
    let mut out = Vec::new();
    for base in [name.to_string(), name.replace('-', "")] {
        for ending in ["", "wards", "erly"] {
            out.push(format!("{base}{ending}"));
        }
    }
    out.dedup();
    out
}
