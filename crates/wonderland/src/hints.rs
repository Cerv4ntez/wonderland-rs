//! The hints dialog: browse topics, reveal hints one at a time.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use wl_data::hints::{Hints, Node};

/// How many hints of each block have been revealed, kept between visits.
pub type Revealed = Rc<RefCell<HashMap<usize, usize>>>;

pub fn show(parent: &impl IsA<gtk::Widget>, hints: Rc<Hints>, revealed: Revealed) {
    let nav = adw::NavigationView::new();
    // The root block holds a single topic ("Game"): start inside it.
    let start = match hints.root() {
        Some(Node::Topics { links, .. }) if links.len() == 1 => links[0],
        _ => 0,
    };
    nav.add(&page(&nav, &hints, &revealed, start, "Hints"));

    let dialog = adw::Dialog::builder()
        .title("Hints")
        .content_width(560)
        .content_height(620)
        .child(&nav)
        .build();
    dialog.present(Some(parent));
}

fn page(
    nav: &adw::NavigationView,
    hints: &Rc<Hints>,
    revealed: &Revealed,
    block: usize,
    title: &str,
) -> adw::NavigationPage {
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    let content = gtk::Box::new(gtk::Orientation::Vertical, 18);
    content.set_margin_top(18);
    content.set_margin_bottom(24);
    content.set_margin_start(12);
    content.set_margin_end(12);

    match hints.nodes.get(block) {
        Some(Node::Topics { titles, links, .. }) => {
            let list = gtk::ListBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .build();
            list.add_css_class("boxed-list");
            for (t, &link) in titles.iter().zip(links) {
                let row = adw::ActionRow::builder()
                    .title(gtk::glib::markup_escape_text(t))
                    .activatable(true)
                    .build();
                row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                let (nav2, hints2, rev2, t2) =
                    (nav.clone(), hints.clone(), revealed.clone(), t.clone());
                row.connect_activated(move |_| nav2.push(&page(&nav2, &hints2, &rev2, link, &t2)));
                list.append(&row);
            }
            content.append(&list);
        }
        Some(Node::Hints { texts, .. }) => {
            content.append(&hint_list(texts.clone(), revealed.clone(), block))
        }
        None => content.append(&gtk::Label::new(Some("These hints could not be read."))),
    }

    let clamp = adw::Clamp::builder()
        .maximum_size(560)
        .child(&content)
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&clamp)
        .build();
    toolbar.set_content(Some(&scroller));
    adw::NavigationPage::builder()
        .title(title)
        .child(&toolbar)
        .build()
}

/// The hints of one topic, mildest first, shown only on request.
fn hint_list(texts: Vec<String>, revealed: Revealed, block: usize) -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    let button = gtk::Button::builder().halign(gtk::Align::Center).build();
    button.add_css_class("pill");

    let add_row = {
        let list = list.clone();
        move |i: usize, text: &str| {
            let label = gtk::Label::builder()
                .label(format!("{}. {}", i + 1, text))
                .wrap(true)
                .xalign(0.0)
                .selectable(true)
                .margin_top(12)
                .margin_bottom(12)
                .margin_start(12)
                .margin_end(12)
                .build();
            list.append(&label);
        }
    };
    let update = {
        let (button, texts) = (button.clone(), texts.clone());
        move |shown: usize| {
            if shown >= texts.len() {
                button.set_label("No More Hints");
                button.set_sensitive(false);
                button.remove_css_class("suggested-action");
            } else {
                button.set_label(&if shown == 0 {
                    format!("Show First Hint (of {})", texts.len())
                } else {
                    format!("Show Next Hint ({} of {})", shown + 1, texts.len())
                });
                button.add_css_class("suggested-action");
            }
        }
    };

    let shown = revealed
        .borrow()
        .get(&block)
        .copied()
        .unwrap_or(0)
        .min(texts.len());
    for (i, t) in texts.iter().take(shown).enumerate() {
        add_row(i, t);
    }
    list.set_visible(shown > 0);
    update(shown);

    let l = list.clone();
    button.connect_clicked(move |_| {
        let n = revealed.borrow().get(&block).copied().unwrap_or(0);
        if let Some(t) = texts.get(n) {
            add_row(n, t);
            revealed.borrow_mut().insert(block, n + 1);
            l.set_visible(true);
            update(n + 1);
        }
    });

    let note = gtk::Label::builder()
        .label("Hints are revealed one at a time, from a gentle nudge to the full answer.")
        .wrap(true)
        .build();
    note.add_css_class("dim-label");
    column.append(&note);
    column.append(&list);
    column.append(&button);
    column
}
