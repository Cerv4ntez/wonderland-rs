//! The map: the original map sheets, redrawn at high resolution, showing
//! only the places the player has been.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use adw::prelude::*;
use gtk::cairo;
use wl_data::map::{Map, Shape};
use wl_data::{Archive, Bitmap, icon};

use crate::draw;

/// Zoom limits; the sheet is scaled to fit the dialog within these.
const MIN_SCALE: f64 = 2.0;
const MAX_SCALE: f64 = 4.0;
const TILE: f64 = 24.0;
/// Room names: their size, and how wide they may be, in map pixels.
const LABEL_SIZE: f64 = 4.6;
const LABEL_WIDTH: f64 = 40.0;

/// A place on a sheet: its location number, position, tile and name.
type Place = (usize, (u16, u16), Option<Bitmap>, Option<String>);

struct Sheet {
    level: u8,
    /// Locations on this level that were visited, with their tiles and
    /// names.
    places: Vec<Place>,
    lines: Vec<Vec<(u16, u16)>>,
    labels: Vec<(String, (u16, u16))>,
    current: Option<usize>,
    origin: (f64, f64),
    size: (f64, f64),
}

/// Show the map, opened at the sheet of the current room.
pub fn show(
    parent: &impl IsA<gtk::Widget>,
    map: Rc<Map>,
    archive: Rc<Archive>,
    visited: &BTreeSet<u8>,
    names: &BTreeMap<u8, String>,
    room: Option<u8>,
) {
    // Map locations are rooms counted from 0.
    let seen: BTreeSet<usize> = visited.iter().map(|&r| r as usize - 1).collect();
    let current = room.map(|r| r as usize - 1);
    let mut levels: Vec<u8> = seen
        .iter()
        .filter_map(|&l| map.locations.get(l))
        .map(|l| l.level)
        .collect();
    levels.sort();
    levels.dedup();

    let dialog = adw::Dialog::builder()
        .title("Map")
        .content_width(900)
        .content_height(680)
        .build();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    toolbar.add_top_bar(&header);

    if levels.is_empty() {
        let page = adw::StatusPage::builder()
            .icon_name("mark-location-symbolic")
            .title("Nowhere Yet")
            .description("Places appear on the map once you have been there.")
            .build();
        toolbar.set_content(Some(&page));
        dialog.set_child(Some(&toolbar));
        dialog.present(Some(parent));
        return;
    }

    let sheets: Vec<Rc<Sheet>> = levels
        .iter()
        .map(|&lv| Rc::new(sheet(&map, &archive, lv, &seen, names, current)))
        .collect();
    let start = current
        .and_then(|c| map.locations.get(c))
        .and_then(|l| levels.iter().position(|&lv| lv == l.level))
        .unwrap_or(0);

    let area = gtk::DrawingArea::new();
    let current_sheet = Rc::new(std::cell::RefCell::new(sheets[start].clone()));
    {
        let cs = current_sheet.clone();
        area.set_draw_func(move |area, cr, w, h| {
            draw_sheet(area, cr, &cs.borrow(), w as f64, h as f64)
        });
    }
    // The whole name of a place, which the map may have had to shorten.
    area.set_has_tooltip(true);
    {
        let cs = current_sheet.clone();
        area.connect_query_tooltip(move |area, x, y, _, tip| {
            let s = cs.borrow();
            let (scale, tx, ty) = placing(&s, area.width() as f64, area.height() as f64);
            let (sx, sy) = ((x as f64 - tx) / scale, (y as f64 - ty) / scale);
            let name = s.places.iter().find_map(|(_, (px, py), _, name)| {
                let (px, py) = (*px as f64, *py as f64);
                (sx >= px - 6.0 && sx < px + TILE + 6.0 && sy >= py - 3.0 && sy < py + TILE + 14.0)
                    .then_some(name.as_ref())
                    .flatten()
            });
            match name {
                Some(n) => {
                    tip.set_text(Some(n));
                    true
                }
                None => false,
            }
        });
    }
    let set_sheet = {
        let area = area.clone();
        let cs = current_sheet.clone();
        move |s: Rc<Sheet>| {
            area.set_content_width((s.size.0 * MIN_SCALE) as i32);
            area.set_content_height((s.size.1 * MIN_SCALE) as i32);
            *cs.borrow_mut() = s;
            area.queue_draw();
        }
    };
    set_sheet(sheets[start].clone());

    if sheets.len() > 1 {
        let names: Vec<String> = levels
            .iter()
            .map(|lv| format!("Sheet {}", lv + 1))
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let dropdown = gtk::DropDown::from_strings(&names);
        dropdown.set_selected(start as u32);
        dropdown.set_tooltip_text(Some("Map Sheet"));
        let sheets = sheets.clone();
        dropdown.connect_selected_notify(move |d| {
            if let Some(s) = sheets.get(d.selected() as usize) {
                set_sheet(s.clone());
            }
        });
        header.pack_start(&dropdown);
    }

    let scroller = gtk::ScrolledWindow::builder().child(&area).build();
    toolbar.set_content(Some(&scroller));
    dialog.set_child(Some(&toolbar));
    dialog.present(Some(parent));
}

fn sheet(
    map: &Map,
    archive: &Archive,
    level: u8,
    seen: &BTreeSet<usize>,
    names: &BTreeMap<u8, String>,
    current: Option<usize>,
) -> Sheet {
    let here =
        |i: usize| map.locations.get(i).is_some_and(|l| l.level == level) && seen.contains(&i);
    let places: Vec<_> = (0..map.locations.len())
        .filter(|&i| here(i))
        .filter_map(|i| {
            let l = &map.locations[i];
            let tile = l
                .tile
                .and_then(|t| icon::load(archive, &format!("map{t}")).ok());
            // Map locations are rooms counted from 0.
            let name = names.get(&(i as u8 + 1)).cloned();
            Some((i, l.pos?, tile, name))
        })
        .collect();

    // A connection is drawn once both of its ends have been visited.
    let mut lines = Vec::new();
    for id in 1..=map.connections.len() as u16 {
        let ends: Vec<usize> = (0..map.locations.len())
            .filter(|&i| map.locations[i].exits.iter().flatten().any(|&c| c == id))
            .collect();
        if ends.is_empty()
            || !ends.iter().all(|&i| seen.contains(&i))
            || !ends.iter().any(|&i| here(i))
        {
            continue;
        }
        if let Some(Shape::Polyline(pts)) = map.connection(id) {
            lines.push(pts.clone());
        }
    }

    let labels = map
        .areas
        .iter()
        .filter(|a| a.locations.iter().any(|&l| here(l as usize)))
        .filter_map(|a| Some((a.name.clone(), a.label_at?)))
        .collect();

    let mut min = (f64::MAX, f64::MAX);
    let mut max = (0f64, 0f64);
    for (_, (x, y), _, _) in &places {
        min = (min.0.min(*x as f64), min.1.min(*y as f64));
        max = (max.0.max(*x as f64 + TILE), max.1.max(*y as f64 + TILE));
    }
    for l in &lines {
        for (x, y) in l {
            min = (min.0.min(*x as f64), min.1.min(*y as f64));
            max = (max.0.max(*x as f64), max.1.max(*y as f64));
        }
    }
    let origin = (min.0 - 40.0, min.1 - 24.0);
    let size = (max.0 - min.0 + 80.0, max.1 - min.1 + 48.0);
    Sheet {
        level,
        places,
        lines,
        labels,
        current,
        origin,
        size,
    }
}

fn draw_sheet(area: &gtk::DrawingArea, cr: &cairo::Context, s: &Sheet, w: f64, h: f64) {
    let fg = area.color();
    let accent = adw::StyleManager::default().accent_color_rgba();
    let _ = s.level;

    let (scale, tx, ty) = placing(s, w, h);
    cr.translate(tx, ty);
    cr.scale(scale, scale);

    // Paths between places, kept clear of the room names.
    cr.push_group();
    cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, 0.55);
    cr.set_line_width(1.5);
    cr.set_line_cap(cairo::LineCap::Round);
    for l in &s.lines {
        if let Some((x, y)) = l.first() {
            cr.move_to(*x as f64 + 0.5, *y as f64 + 0.5);
        }
        for (x, y) in l.iter().skip(1) {
            cr.line_to(*x as f64 + 0.5, *y as f64 + 0.5);
        }
        let _ = cr.stroke();
    }
    let layout = label_layout(cr);
    cr.set_operator(cairo::Operator::Clear);
    for (i, (x, y), _, name) in &s.places {
        let Some(name) = name else { continue };
        layout.set_height(if crowded(s, *x, *y) { -1 } else { -2 });
        layout.set_text(name);
        let (lx, ly, lw, lh) = label_box(&layout, *x, *y, Some(*i) == s.current);
        rounded(cr, lx + (LABEL_WIDTH - lw) / 2.0 - 1.5, ly - 0.5, lw + 3.0, lh + 1.0, 1.5);
        let _ = cr.fill();
    }
    cr.set_operator(cairo::Operator::Over);
    let _ = cr.pop_group_to_source();
    let _ = cr.paint();

    // Places.
    for (i, (x, y), tile, _) in &s.places {
        let (x, y) = (*x as f64, *y as f64);
        let is_current = Some(*i) == s.current;
        if is_current {
            rounded(cr, x - 3.0, y - 3.0, TILE + 6.0, TILE + 6.0, 4.0);
            cr.set_source_rgba(
                accent.red() as f64,
                accent.green() as f64,
                accent.blue() as f64,
                1.0,
            );
            let _ = cr.fill();
        }
        // Paper behind the tile so paths do not show through.
        cr.rectangle(x, y, TILE, TILE);
        cr.set_source_rgba(0.5, 0.5, 0.5, 0.12);
        let _ = cr.fill();
        let ink = if is_current {
            gtk::gdk::RGBA::new(1.0, 1.0, 1.0, 1.0)
        } else {
            fg
        };
        if let Some(t) = tile {
            draw::bitmap(cr, t, x, y, 1.0, &ink);
        }
    }

    // Room names, under their tiles.
    let layout = label_layout(cr);
    for (i, (x, y), _, name) in &s.places {
        let Some(name) = name else { continue };
        let is_current = Some(*i) == s.current;
        if is_current {
            cr.set_source_rgba(accent.red() as f64, accent.green() as f64, accent.blue() as f64, 1.0);
        } else {
            cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, 0.75);
        }
        layout.set_height(if crowded(s, *x, *y) { -1 } else { -2 });
        layout.set_text(name);
        let (lx, ly, _, _) = label_box(&layout, *x, *y, is_current);
        cr.move_to(lx, ly);
        pangocairo::functions::show_layout(cr, &layout);
    }

    // Area names.
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size(7.0);
    cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, 0.8);
    for (name, (x, y)) in &s.labels {
        cr.move_to(*x as f64, *y as f64 + 6.0);
        let _ = cr.show_text(name);
    }
}

/// How room names are set: small, centred, in at most two lines.
fn label_layout(cr: &cairo::Context) -> gtk::pango::Layout {
    let layout = pangocairo::functions::create_layout(cr);
    let mut font = gtk::pango::FontDescription::from_string("Sans");
    font.set_absolute_size(LABEL_SIZE * gtk::pango::SCALE as f64);
    layout.set_font_description(Some(&font));
    layout.set_width((LABEL_WIDTH * gtk::pango::SCALE as f64) as i32);
    layout.set_height(-2);
    layout.set_wrap(gtk::pango::WrapMode::WordChar);
    layout.set_ellipsize(gtk::pango::EllipsizeMode::End);
    layout.set_alignment(gtk::pango::Alignment::Center);
    layout
}

/// Where the name of the place at `(x, y)` goes: the layout's top left,
/// and the size of its text.
/// Whether another place sits right below the one at `(x, y)`, leaving
/// room for only one line of its name.
fn crowded(s: &Sheet, x: u16, y: u16) -> bool {
    s.places.iter().any(|(_, (ox, oy), _, _)| {
        let (dx, dy) = (*ox as f64 - x as f64, *oy as f64 - y as f64);
        dx.abs() < LABEL_WIDTH * 0.75 && dy > 0.0 && dy < TILE + 2.0 * LABEL_SIZE + 6.0
    })
}

fn label_box(layout: &gtk::pango::Layout, x: u16, y: u16, current: bool) -> (f64, f64, f64, f64) {
    let (_, logical) = layout.pixel_extents();
    let below = if current { 4.5 } else { 1.5 };
    (
        x as f64 + TILE / 2.0 - LABEL_WIDTH / 2.0,
        y as f64 + TILE + below,
        logical.width() as f64,
        logical.height() as f64,
    )
}

/// Scale and offset of the sheet in a widget of size `(w, h)`: centred,
/// in whole and half steps that keep the one-pixel tiles crisp.
fn placing(s: &Sheet, w: f64, h: f64) -> (f64, f64, f64) {
    let fit = (w / s.size.0).min(h / s.size.1);
    let scale = ((fit * 2.0).floor() / 2.0).clamp(MIN_SCALE, MAX_SCALE);
    let (sw, sh) = (s.size.0 * scale, s.size.1 * scale);
    let tx = ((w - sw) / 2.0).max(0.0).round() - s.origin.0 * scale;
    let ty = ((h - sh) / 2.0).max(0.0).round() - s.origin.1 * scale;
    (scale, tx, ty)
}

fn rounded(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 3.0 * PI / 2.0);
    cr.close_path();
}
