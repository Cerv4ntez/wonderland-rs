//! The Restore Game dialog: the saved games on a timeline, newest first,
//! grouped by day, each with its room, time and score.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::draw::Surface;
use crate::saves::{self, Entry, Kind, Save};

/// One save in the timeline, with a picture of its room if there is one.
pub struct Shown {
    pub entry: Entry,
    pub picture: Option<Surface>,
}

/// Show the dialog. `done` runs once: with the save picked, or `None`
/// when the dialog is closed without one.
pub fn show(parent: &impl IsA<gtk::Widget>, saves: Vec<Shown>, done: impl Fn(Option<Save>) + 'static) {
    let dialog = adw::Dialog::builder()
        .title("Restore Game")
        .content_width(480)
        .content_height(620)
        .build();
    let chosen: Rc<RefCell<Option<Save>>> = Default::default();
    let done = Rc::new(done);
    {
        let (chosen, done) = (chosen.clone(), done.clone());
        dialog.connect_closed(move |_| done(chosen.borrow_mut().take()));
    }
    let pick = {
        let (dialog, chosen) = (dialog.clone(), chosen.clone());
        Rc::new(move |save: Save| {
            *chosen.borrow_mut() = Some(save);
            dialog.close();
        })
    };

    let header = adw::HeaderBar::new();
    let open = gtk::Button::builder()
        .icon_name("document-open-symbolic")
        .tooltip_text("Restore from a File…")
        .build();
    {
        let (pick, dialog) = (pick.clone(), dialog.clone());
        open.connect_clicked(move |_| open_file(&dialog, pick.clone()));
    }
    header.pack_start(&open);

    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    let empty = adw::StatusPage::builder()
        .icon_name("document-open-recent-symbolic")
        .title("No Saved Games")
        .description("Games are saved by themselves whenever you enter another room.")
        .build();
    if saves.is_empty() {
        view.set_content(Some(&empty));
    } else {
        let list = timeline(saves, pick, {
            let (view, empty) = (view.clone(), empty.clone());
            move || view.set_content(Some(&empty))
        });
        view.set_content(Some(&list));
    }
    dialog.set_child(Some(&view));
    dialog.present(Some(parent));
}

fn timeline(
    saves: Vec<Shown>,
    pick: Rc<dyn Fn(Save)>,
    all_gone: impl Fn() + 'static,
) -> gtk::ScrolledWindow {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .margin_top(6)
        .margin_bottom(18)
        .margin_start(12)
        .margin_end(12)
        .build();
    let today = glib::DateTime::now_local().ok();
    let left = Rc::new(Cell::new(saves.len()));
    let all: Rc<Vec<Save>> = Rc::new(saves.iter().map(|s| s.entry.save.clone()).collect());
    let all_gone = Rc::new(all_gone);
    let count = saves.len();
    let mut day = String::new();
    let mut list: Option<gtk::ListBox> = None;
    for (i, shown) in saves.into_iter().enumerate() {
        let time = glib::DateTime::from_unix_local(shown.entry.save.time).ok();
        let this_day = time
            .as_ref()
            .map(|t| day_name(t, today.as_ref()))
            .unwrap_or_default();
        if list.is_none() || this_day != day {
            day = this_day;
            let label = gtk::Label::builder()
                .label(&day)
                .xalign(0.0)
                .margin_top(18)
                .margin_bottom(6)
                .margin_start(6)
                .build();
            label.add_css_class("heading");
            column.append(&label);
            let l = gtk::ListBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .build();
            l.add_css_class("timeline");
            {
                let (pick, all) = (pick.clone(), all.clone());
                // Each row is named after its place in `all`.
                l.connect_row_activated(move |_, row| {
                    let i: Option<usize> = row.widget_name().parse().ok();
                    if let Some(save) = i.and_then(|i| all.get(i)) {
                        pick(save.clone());
                    }
                });
            }
            column.append(&l);
            list = Some(l);
        }
        let first = i == 0;
        let last = i + 1 == count;
        let row = row(&shown, time.as_ref(), first, last);
        row.set_widget_name(&i.to_string());
        if let Some(remove) = row.first_child().and_then(|b| b.last_child()) {
            let (path, row, left, all_gone) = (
                shown.entry.path.clone(),
                row.clone(),
                left.clone(),
                all_gone.clone(),
            );
            if let Ok(button) = remove.downcast::<gtk::Button>() {
                button.connect_clicked(move |_| {
                    if std::fs::remove_file(&path).is_ok() {
                        if let Some(l) = row.parent().and_downcast::<gtk::ListBox>() {
                            l.remove(&row);
                        }
                        left.set(left.get() - 1);
                        if left.get() == 0 {
                            all_gone();
                        }
                    }
                });
            }
        }
        if let Some(l) = &list {
            l.append(&row);
        }
    }
    let clamp = adw::Clamp::builder().maximum_size(560).child(&column).build();
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&clamp)
        .build()
}

/// A row: the timeline's line and dot, the room's picture, what and when,
/// and a button to delete the save.
fn row(shown: &Shown, time: Option<&glib::DateTime>, first: bool, last: bool) -> gtk::ListBoxRow {
    let save = &shown.entry.save;
    let manual = save.kind == Kind::Manual;

    let line = gtk::DrawingArea::builder().width_request(26).build();
    line.set_draw_func(move |area, cr, w, h| {
        let colour = area.color();
        let (x, y) = (w as f64 / 2.0, h as f64 / 2.0);
        cr.set_source_rgba(
            colour.red() as f64,
            colour.green() as f64,
            colour.blue() as f64,
            0.3,
        );
        cr.set_line_width(2.0);
        cr.move_to(x, if first { y } else { 0.0 });
        cr.line_to(x, if last { y } else { h as f64 });
        let _ = cr.stroke();
        let accent = adw::StyleManager::default().accent_color_rgba();
        cr.set_source_rgba(
            accent.red() as f64,
            accent.green() as f64,
            accent.blue() as f64,
            1.0,
        );
        // Saves of the player's own are filled dots; autosaves are rings.
        if manual {
            cr.arc(x, y, 6.0, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
        } else {
            cr.arc(x, y, 4.5, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
        }
    });

    let thumb = gtk::DrawingArea::builder()
        .width_request(88)
        .height_request(55)
        .valign(gtk::Align::Center)
        .margin_top(8)
        .margin_bottom(8)
        .build();
    thumb.add_css_class("save-picture");
    if let Some(p) = &shown.picture {
        let surface = p.surface.clone();
        let (pw, ph) = (p.width, p.height);
        thumb.set_draw_func(move |_, cr, w, h| {
            let s = Surface {
                surface: surface.clone(),
                width: pw,
                height: ph,
            };
            s.draw_fit(cr, w as f64, h as f64, true);
        });
    }

    let title = if save.title.is_empty() {
        "Saved Game".to_string()
    } else {
        save.title.clone()
    };
    let title = gtk::Label::builder()
        .label(&title)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    title.add_css_class("heading");
    let clock = time
        .and_then(|t| t.format("%H:%M").ok())
        .map(|t| t.to_string())
        .unwrap_or_default();
    let details = gtk::Label::builder()
        .label(format!("{clock} · Score {} of {}", save.score.0, save.score.1))
        .xalign(0.0)
        .build();
    details.add_css_class("numeric");
    let kind = gtk::Label::builder()
        .label(if manual { "Saved by you" } else { "Autosave" })
        .xalign(0.0)
        .build();
    kind.add_css_class("caption");
    kind.add_css_class("dim-label");
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .valign(gtk::Align::Center)
        .hexpand(true)
        .spacing(2)
        .build();
    text.append(&title);
    text.append(&details);
    text.append(&kind);

    let remove = gtk::Button::builder()
        .icon_name("user-trash-symbolic")
        .tooltip_text("Delete This Save")
        .valign(gtk::Align::Center)
        .build();
    remove.add_css_class("flat");
    remove.add_css_class("circular");

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .margin_end(6)
        .build();
    content.append(&line);
    content.append(&thumb);
    content.append(&text);
    content.append(&remove);
    let row = gtk::ListBoxRow::builder()
        .child(&content)
        .activatable(true)
        .build();
    let when = time
        .map(|t| format!("{} {clock}", date(t, true)))
        .unwrap_or_default();
    row.update_property(&[gtk::accessible::Property::Label(&format!(
        "{}, {when}, score {}",
        save.title, save.score.0
    ))]);
    row
}

/// "Today", "Yesterday", or the date.
fn day_name(t: &glib::DateTime, today: Option<&glib::DateTime>) -> String {
    let ymd = |d: &glib::DateTime| (d.year(), d.day_of_year());
    if let Some(now) = today {
        if ymd(t) == ymd(now) {
            return "Today".into();
        }
        if let Ok(y) = now.add_days(-1)
            && ymd(t) == ymd(&y)
        {
            return "Yesterday".into();
        }
        return date(t, t.year() != now.year());
    }
    date(t, true)
}

/// "Thursday, 10 December", in English like the story, whatever the
/// desktop's language.
pub fn date(t: &glib::DateTime, year: bool) -> String {
    const DAYS: [&str; 7] = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let day = DAYS[(t.day_of_week() as usize).clamp(1, 7) - 1];
    let month = MONTHS[(t.month() as usize).clamp(1, 12) - 1];
    let mut s = format!("{day}, {} {month}", t.day_of_month());
    if year {
        s.push_str(&format!(" {}", t.year()));
    }
    s
}

/// Pick a save file from anywhere, also a bare save of the original
/// program (just the story's bytes).
fn open_file(parent: &adw::Dialog, pick: Rc<dyn Fn(Save)>) {
    let window = parent.root().and_downcast::<gtk::Window>();
    let chooser = gtk::FileDialog::builder()
        .title("Restore from a File")
        .modal(true)
        .build();
    chooser.open(window.as_ref(), gio::Cancellable::NONE, move |res| {
        let Some(path) = res.ok().and_then(|f| f.path()) else {
            return;
        };
        let Ok(data) = std::fs::read(&path) else {
            return;
        };
        let save = Save::decode(&data).unwrap_or_else(|| Save {
            time: saves::now(),
            kind: Kind::Manual,
            score: (0, 0),
            room: None,
            title: path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            visited: Default::default(),
            pictures: Default::default(),
            names: Default::default(),
            bytes: data,
        });
        pick(save);
    });
}
