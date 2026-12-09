//! Words in the story text that can be clicked: things that are here
//! (to examine them) and the directions one can go.

use std::collections::HashMap;

use adw::prelude::*;

pub const TAG: &str = "link";

/// What clicking a word does.
pub type Targets = HashMap<String, String>;

/// Style the link tag and make linked words clickable; `activate` gets
/// the command of the word clicked.
pub fn setup(
    text: &gtk::TextView,
    targets: std::rc::Rc<std::cell::RefCell<Targets>>,
    activate: impl Fn(String) + 'static,
) {
    let buffer = text.buffer();
    buffer.tag_table().add(
        &gtk::TextTag::builder()
            .name(TAG)
            .underline(gtk::pango::Underline::Single)
            .underline_rgba(&gtk::gdk::RGBA::new(0.21, 0.52, 0.89, 0.8))
            .build(),
    );

    let click = gtk::GestureClick::builder().button(1).build();
    let view = text.clone();
    click.connect_released(move |_, n, x, y| {
        if n != 1 || view.buffer().has_selection() {
            return;
        }
        let Some(word) = word_at(&view, x, y) else {
            return;
        };
        let cmd = target(&targets.borrow(), &word).cloned();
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
fn target<'a>(targets: &'a Targets, word: &str) -> Option<&'a String> {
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
    let tag = view.buffer().tag_table().lookup(TAG)?;
    if !iter.has_tag(&tag) {
        return None;
    }
    let mut start = iter;
    if !start.starts_tag(Some(&tag)) {
        start.backward_to_tag_toggle(Some(&tag));
    }
    let mut end = iter;
    end.forward_to_tag_toggle(Some(&tag));
    Some(start.text(&end).to_string())
}

/// Underline the words of `targets` in the text from char offset `from`
/// on, leaving out headings and the player's own commands. Earlier links
/// are taken away: what they named may no longer be at hand.
pub fn mark(buffer: &gtk::TextBuffer, from: i32, targets: &Targets) {
    let Some(tag) = buffer.tag_table().lookup(TAG) else {
        return;
    };
    buffer.remove_tag(&tag, &buffer.start_iter(), &buffer.end_iter());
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
        if target(targets, &a.text(&b)).is_some() {
            buffer.apply_tag(&tag, &a, &b);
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
pub fn direction_words(command: &str) -> &'static [&'static str] {
    match command {
        "n" => &["north", "northwards"],
        "ne" => &["northeast", "north-east", "northeastwards"],
        "e" => &["east", "eastwards"],
        "se" => &["southeast", "south-east", "southeastwards"],
        "s" => &["south", "southwards"],
        "sw" => &["southwest", "south-west", "southwestwards"],
        "w" => &["west", "westwards"],
        "nw" => &["northwest", "north-west", "northwestwards"],
        _ => &[],
    }
}
