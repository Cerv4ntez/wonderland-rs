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
/// the command of the word clicked.
pub fn setup(
    text: &gtk::TextView,
    targets: std::rc::Rc<std::cell::RefCell<Targets>>,
    activate: impl Fn(String) + 'static,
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

    let click = gtk::GestureClick::builder().button(1).build();
    let view = text.clone();
    click.connect_released(move |_, n, x, y| {
        if n != 1 || view.buffer().has_selection() {
            return;
        }
        let Some(word) = word_at(&view, x, y) else {
            return;
        };
        let cmd = target(&targets.borrow(), &word).map(|t| t.0.clone());
        if let Some(cmd) = cmd {
            activate(cmd);
        }
    });
    text.add_controller(click);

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
/// on, leaving out headings and the player's own commands. Earlier links
/// are taken away: what they named may no longer be at hand.
pub fn mark(buffer: &gtk::TextBuffer, from: i32, targets: &Targets) {
    for name in [TAG, SCENERY_TAG] {
        if let Some(tag) = buffer.tag_table().lookup(name) {
            buffer.remove_tag(&tag, &buffer.start_iter(), &buffer.end_iter());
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
