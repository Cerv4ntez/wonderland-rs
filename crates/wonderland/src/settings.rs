//! Preferences, kept as `key=value` lines in
//! `~/.config/wonderland-rs/settings`, and the dialog to change them.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Font family of the story text; empty for the desktop's font.
    pub font: String,
    /// Story text size, in percent of the desktop's.
    pub text_size: f64,
    /// Smooth (rather than pixel-sharp) scaling of pictures.
    pub smooth_pictures: bool,
    /// The EGA pictures rather than the VGA ones.
    pub ega: bool,
    /// Full room descriptions on every visit ("verbose").
    pub verbose: bool,
    /// Play the animations some pictures have.
    pub animations: bool,
    pub music: bool,
    /// 0.0 ..= 1.0
    pub volume: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            font: String::new(),
            text_size: 112.0,
            smooth_pictures: false,
            ega: false,
            verbose: true,
            animations: true,
            music: true,
            volume: 0.6,
        }
    }
}

fn file() -> PathBuf {
    glib::user_config_dir()
        .join("wonderland-rs")
        .join("settings")
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Settings::default();
        let Ok(text) = std::fs::read_to_string(file()) else {
            return s;
        };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "font" => s.font = v.to_string(),
                "text-size" => s.text_size = v.parse().unwrap_or(s.text_size).clamp(60.0, 250.0),
                "smooth-pictures" => s.smooth_pictures = v == "true",
                "pictures" => s.ega = v == "ega",
                "animations" => s.animations = v == "true",
                "verbose" => s.verbose = v == "true",
                "music" => s.music = v == "true",
                "volume" => s.volume = v.parse().unwrap_or(s.volume).clamp(0.0, 1.0),
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let f = file();
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let text = format!(
            "font={}\ntext-size={}\nsmooth-pictures={}\npictures={}\nanimations={}\nverbose={}\nmusic={}\nvolume={}\n",
            self.font.replace('\n', " "),
            self.text_size,
            self.smooth_pictures,
            if self.ega { "ega" } else { "vga" },
            self.animations,
            self.verbose,
            self.music,
            self.volume
        );
        if let Err(e) = std::fs::write(&f, text) {
            eprintln!("wonderland: cannot save {}: {e}", f.display());
        }
    }

    /// CSS for the story text.
    pub fn css(&self) -> String {
        let family = if self.font.is_empty() {
            String::new()
        } else {
            format!(
                "font-family: \"{}\";",
                self.font.replace(['"', '\\', ';', '}'], "")
            )
        };
        format!(
            "textview.story {{ font-size: {:.0}%; {family} }}",
            self.text_size
        )
    }
}

thread_local! {
    static PROVIDER: gtk::CssProvider = gtk::CssProvider::new();
}

/// Apply the text settings to every window.
pub fn apply_css(s: &Settings) {
    PROVIDER.with(|p| {
        p.load_from_string(&s.css());
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                p,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
        }
    });
}

/// The preferences dialog. `changed` runs after every change, with the
/// settings already saved and the text style applied.
pub fn show(
    parent: &impl IsA<gtk::Widget>,
    settings: Rc<RefCell<Settings>>,
    music_available: bool,
    changed: impl Fn(&Settings) + 'static,
) {
    let changed = Rc::new(changed);
    let update = {
        let settings = settings.clone();
        let changed = changed.clone();
        move |f: &dyn Fn(&mut Settings)| {
            let s = {
                let mut s = settings.borrow_mut();
                f(&mut s);
                s.clone()
            };
            s.save();
            apply_css(&s);
            changed(&s);
        }
    };
    let update = Rc::new(update);
    let current = settings.borrow().clone();

    let page = adw::PreferencesPage::new();

    // ---- text
    let text = adw::PreferencesGroup::builder().title("Story Text").build();
    let font_row = adw::ActionRow::builder()
        .title("Font")
        .subtitle(if current.font.is_empty() {
            "Desktop font".to_string()
        } else {
            current.font.clone()
        })
        .build();
    let font_button = gtk::FontDialogButton::builder()
        .dialog(&gtk::FontDialog::builder().title("Story Font").build())
        .level(gtk::FontLevel::Family)
        .use_size(false)
        .valign(gtk::Align::Center)
        .build();
    if !current.font.is_empty() {
        font_button.set_font_desc(&gtk::pango::FontDescription::from_string(&current.font));
    }
    let reset = gtk::Button::builder()
        .icon_name("edit-undo-symbolic")
        .tooltip_text("Use the Desktop Font")
        .valign(gtk::Align::Center)
        .sensitive(!current.font.is_empty())
        .build();
    reset.add_css_class("flat");
    {
        let (u, row, reset) = (update.clone(), font_row.clone(), reset.clone());
        font_button.connect_font_desc_notify(move |b| {
            let family = b
                .font_desc()
                .and_then(|d| d.family().map(|f| f.to_string()))
                .unwrap_or_default();
            row.set_subtitle(if family.is_empty() {
                "Desktop font"
            } else {
                &family
            });
            reset.set_sensitive(!family.is_empty());
            u(&|s| s.font = family.clone());
        });
    }
    {
        let (u, row) = (update.clone(), font_row.clone());
        reset.connect_clicked(move |b| {
            row.set_subtitle("Desktop font");
            b.set_sensitive(false);
            u(&|s| s.font.clear());
        });
    }
    font_row.add_suffix(&reset);
    font_row.add_suffix(&font_button);
    text.add(&font_row);

    let size = adw::SpinRow::builder()
        .title("Text Size")
        .subtitle("Percent of the desktop’s text size")
        .adjustment(&gtk::Adjustment::new(
            current.text_size,
            60.0,
            250.0,
            5.0,
            20.0,
            0.0,
        ))
        .build();
    {
        let u = update.clone();
        size.connect_value_notify(move |r| {
            let v = r.value();
            u(&|s| s.text_size = v);
        });
    }
    text.add(&size);
    let verbose = adw::SwitchRow::builder()
        .title("Full Room Descriptions")
        .subtitle("Describe a room on every visit, not only the first")
        .active(current.verbose)
        .build();
    {
        let u = update.clone();
        verbose.connect_active_notify(move |r| {
            let v = r.is_active();
            u(&|s| s.verbose = v);
        });
    }
    text.add(&verbose);
    page.add(&text);

    // ---- pictures
    let pictures = adw::PreferencesGroup::builder().title("Pictures").build();
    let style = adw::ComboRow::builder()
        .title("Graphics")
        .subtitle("VGA, as on the Amiga, or the 16 fixed colours of EGA")
        .model(&gtk::StringList::new(&["VGA", "EGA"]))
        .selected(if current.ega { 1 } else { 0 })
        .build();
    {
        let u = update.clone();
        style.connect_selected_notify(move |r| {
            let ega = r.selected() == 1;
            u(&|s| s.ega = ega);
        });
    }
    pictures.add(&style);
    let smooth = adw::SwitchRow::builder()
        .title("Smooth Scaling")
        .subtitle("Blend pixels when enlarging pictures, instead of keeping them sharp")
        .active(current.smooth_pictures)
        .build();
    {
        let u = update.clone();
        smooth.connect_active_notify(move |r| {
            let v = r.is_active();
            u(&|s| s.smooth_pictures = v);
        });
    }
    pictures.add(&smooth);
    let animations = adw::SwitchRow::builder()
        .title("Animations")
        .subtitle("Play the moving parts some pictures have")
        .active(current.animations)
        .build();
    {
        let u = update.clone();
        animations.connect_active_notify(move |r| {
            let v = r.is_active();
            u(&|s| s.animations = v);
        });
    }
    pictures.add(&animations);
    page.add(&pictures);

    // ---- music
    let music = adw::PreferencesGroup::builder()
        .title("Music")
        .description(if music_available {
            "Played with the General MIDI SoundFont installed on this computer."
        } else {
            "No SoundFont or sound device was found. Install a General MIDI SoundFont \
             (such as FluidR3_GM.sf2 in /usr/share/soundfonts) to hear the music."
        })
        .build();
    let on = adw::SwitchRow::builder()
        .title("Play Music")
        .active(current.music)
        .sensitive(music_available)
        .build();
    let volume_row = adw::ActionRow::builder()
        .title("Volume")
        .sensitive(music_available && current.music)
        .build();
    let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 5.0);
    volume.set_value(current.volume * 100.0);
    volume.set_hexpand(true);
    volume.set_valign(gtk::Align::Center);
    volume.set_width_request(200);
    {
        let u = update.clone();
        volume.connect_value_changed(move |v| {
            let v = v.value() / 100.0;
            u(&|s| s.volume = v);
        });
    }
    volume_row.add_suffix(&volume);
    {
        let (u, row) = (update.clone(), volume_row.clone());
        on.connect_active_notify(move |r| {
            let v = r.is_active();
            row.set_sensitive(v);
            u(&|s| s.music = v);
        });
    }
    music.add(&on);
    music.add(&volume_row);
    page.add(&music);

    let dialog = adw::PreferencesDialog::new();
    dialog.add(&page);
    dialog.present(Some(parent));
}
