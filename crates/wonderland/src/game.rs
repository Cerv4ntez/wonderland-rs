//! A game session without any GUI: drives the VM, tidies its text into
//! lines, and keeps the state the panels show (room, exits, visited rooms).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use wl_data::hints::Hints;
use wl_data::{Archive, Map, Picture, picture};
use wl_vm::{Event, Exit, Input, Object, Status, Story, Vm, Window, World};

use crate::saves::{self, Save};

/// How much to run per main-loop slice. About one move takes 1–2 million.
const SLICE: usize = 300_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Normal,
    /// A room name, printed before its description.
    Heading,
    /// What the player typed, echoed back.
    Command,
    /// A message from this program, not from the story.
    Note,
}

/// What the window has to do after running the story for a while.
#[derive(Debug, Clone)]
pub enum Update {
    Line(String, LineKind),
    Picture(Option<Rc<Picture>>),
    /// The room or the exits changed.
    Location,
    /// Objects may have moved; refresh the item lists.
    Items,
    OpenWindow(Window),
    /// Play this score, or stop the music.
    Music(Option<String>),
    Restarted,
    /// A saved game was taken up at the start: what to tell the player.
    Resumed(Save),
}

/// Why the session stopped running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wait {
    /// Still busy: call [`Game::pump`] again soon.
    Busy,
    Input,
    Save(Vec<u8>),
    Load(usize),
    Ended,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct Item {
    pub id: u16,
    /// Noun with its first adjective: "blue dress".
    pub name: String,
    /// The noun alone: "dress".
    pub noun: String,
}

pub struct Game {
    vm: Vm,
    pub archive: Rc<Archive>,
    pub map: Option<Rc<Map>>,
    pub hints: Option<Rc<Hints>>,
    nouns: Vec<String>,
    adjectives: Vec<String>,
    pictures: BTreeMap<String, Rc<Picture>>,
    /// Which set of pictures to show.
    picture_set: picture::Set,
    /// The picture shown now, by name.
    shown: Option<String>,
    /// The story sends a room's picture only on the first visit, so
    /// remember which picture belongs to which room.
    room_pictures: BTreeMap<u8, String>,

    pub room: Option<u8>,
    pub exits: Vec<Exit>,
    pub visited: BTreeSet<u8>,
    pub room_title: String,
    /// Names of rooms, as their headings say.
    names: BTreeMap<u8, String>,

    partial: String,
    expect_heading: bool,
    /// Commands sent by this program whose replies are not shown.
    hidden: usize,
    /// Commands to send by this program, one after the other, before the
    /// player gets the prompt.
    pending: std::collections::VecDeque<(String, Reply)>,
    /// Ask for full room descriptions on every visit, not just the first.
    pub verbose: bool,
    started: bool,
    /// Where saves go; `None` saves nothing by itself.
    pub saves: Option<std::path::PathBuf>,
    /// The save to take up once the story has started.
    pub resume: Option<Save>,
    /// The room of the last save, so moving elsewhere saves again.
    saved_room: Option<u8>,
}

/// Whether the reply to a command this program sends is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reply {
    Hidden,
    Shown,
}

impl Game {
    pub fn open(dir: &Path) -> Result<Self, String> {
        let archive = Archive::open(dir).map_err(|e| e.to_string())?;
        let story = Story::from_archive(&archive).map_err(|e| e.to_string())?;
        let map = Map::load(&archive).ok().map(Rc::new);
        let hints = Hints::load(&archive).ok().map(Rc::new);
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as u32)
            .unwrap_or(1);
        let vm = Vm::new(story, seed);
        let nouns = wl_vm::state::dictionary_bank(vm.dictionary(), 6);
        let adjectives = wl_vm::state::dictionary_bank(vm.dictionary(), 5);
        Ok(Game {
            vm,
            archive: Rc::new(archive),
            map,
            hints,
            nouns,
            adjectives,
            pictures: BTreeMap::new(),
            picture_set: picture::Set::default(),
            shown: None,
            room_pictures: BTreeMap::new(),
            room: None,
            exits: Vec::new(),
            visited: BTreeSet::new(),
            room_title: String::new(),
            names: BTreeMap::new(),
            partial: String::new(),
            expect_heading: false,
            hidden: 0,
            pending: Default::default(),
            verbose: true,
            started: false,
            saves: None,
            resume: None,
            saved_room: None,
        })
    }

    /// Run the story for one slice and collect what changed.
    pub fn pump(&mut self, out: &mut Vec<Update>) -> Wait {
        let status = self.vm.run(SLICE);
        for e in self.vm.take_events() {
            self.handle(e, out);
        }
        match status {
            Status::Running => Wait::Busy,
            Status::NeedLine => {
                self.end_of_output(out);
                out.push(Update::Items);
                if !self.started {
                    // The original front end switched pictures on itself.
                    self.started = true;
                    self.queue("graphics", Reply::Hidden);
                    if self.verbose {
                        self.queue("verbose", Reply::Hidden);
                    }
                    if self.resume.is_some() {
                        self.queue("restore", Reply::Hidden);
                    }
                }
                self.hidden = self.hidden.saturating_sub(1);
                if let Some((cmd, reply)) = self.pending.pop_front() {
                    match reply {
                        Reply::Hidden => self.send_hidden(&cmd),
                        Reply::Shown => self.vm.send_line(&cmd),
                    }
                    return Wait::Busy;
                }
                self.autosave(out);
                Wait::Input
            }
            Status::Save(b) => Wait::Save(b),
            Status::Load(n) => match self.resume.take() {
                Some(save) => {
                    if self.restore(Some(&save)) {
                        out.push(Update::Resumed(save));
                    }
                    Wait::Busy
                }
                None => Wait::Load(n),
            },
            Status::Stopped => {
                self.end_of_output(out);
                Wait::Ended
            }
            Status::Fault(f) => Wait::Failed(f),
        }
    }

    fn handle(&mut self, e: Event, out: &mut Vec<Update>) {
        match e {
            Event::Text(t) => {
                if self.hidden == 0 {
                    self.add_text(&t, out)
                }
            }
            Event::Picture(name) => {
                if let Some(r) = self.room {
                    self.room_pictures.insert(r, name.clone());
                }
                self.shown = Some(name.clone());
                out.push(Update::Picture(self.picture(&name)));
            }
            Event::PictureOff => {}
            Event::Location { room, exits } => {
                self.room = Some(room);
                self.exits = exits;
                self.visited.insert(room);
                self.expect_heading = true;
                self.shown = self.room_pictures.get(&room).cloned();
                let pic = self.shown.clone().and_then(|n| self.picture(&n));
                out.push(Update::Picture(pic));
                out.push(Update::Location);
            }
            Event::ExitsChanged { room, exits } => {
                if Some(room) == self.room {
                    self.exits = exits;
                    out.push(Update::Location);
                }
            }
            Event::OpenWindow(w) => out.push(Update::OpenWindow(w)),
            Event::Restarted => {
                self.visited.clear();
                self.room_pictures.clear();
                self.room = None;
                self.started = false;
                out.push(Update::Restarted);
            }
            Event::Music(name) => out.push(Update::Music(Some(name))),
            Event::MusicStop => out.push(Update::Music(None)),
            Event::Unknown { .. } => {}
        }
    }

    /// The bytes of a music score (a MIDI file).
    pub fn music_score(&self, name: &str) -> Option<&[u8]> {
        self.archive
            .find(wl_data::Kind::Data, name)
            .next()
            .map(|e| self.archive.bytes(e))
    }

    pub fn picture_set(&self) -> picture::Set {
        self.picture_set
    }

    /// The names of `rooms`: from their headings seen so far, or, when
    /// `ask` (the story waits for a line), by looking into them on a copy
    /// of the story.
    pub fn room_names(&mut self, rooms: &BTreeSet<u8>, ask: bool) -> BTreeMap<u8, String> {
        for &r in rooms {
            if ask && !self.names.contains_key(&r) {
                let name = self.vm.look_in(r as u16).and_then(|t| {
                    let line = t.lines().map(tidy).find(|l| !l.is_empty())?;
                    let line = line.strip_prefix("> ").unwrap_or(&line).to_string();
                    is_title(&line).then_some(line)
                });
                if let Some(n) = name {
                    self.names.insert(r, n);
                }
            }
        }
        // Rooms not seen in the light: what the story calls them.
        let world = World::new(&self.vm);
        rooms
            .iter()
            .filter_map(|&r| match self.names.get(&r) {
                Some(n) => Some((r, n.clone())),
                None => {
                    let o = world.object(r as u16)?;
                    let name: Vec<String> = self
                        .name(&world, &o)
                        .split(' ')
                        .map(capitalise)
                        .collect();
                    Some((r, name.join(" ")))
                }
            })
            .collect()
    }

    /// Show pictures from `set` from now on; the picture shown now, as it
    /// looks in that set.
    pub fn set_picture_set(&mut self, set: picture::Set) -> Option<Rc<Picture>> {
        if set != self.picture_set {
            self.picture_set = set;
            self.pictures.clear();
        }
        let name = self.shown.clone()?;
        self.picture(&name)
    }

    fn picture(&mut self, name: &str) -> Option<Rc<Picture>> {
        if let Some(p) = self.pictures.get(name) {
            return Some(p.clone());
        }
        let p = Rc::new(picture::load_from(&self.archive, name, self.picture_set).ok()?);
        self.pictures.insert(name.to_string(), p.clone());
        Some(p)
    }

    /// Send what the player typed.
    pub fn send(&mut self, line: &str, out: &mut Vec<Update>) {
        out.push(Update::Line(line.to_string(), LineKind::Command));
        self.vm.send_line(line);
    }

    /// Send a command whose reply is not shown.
    pub fn send_hidden(&mut self, line: &str) {
        self.hidden += 1;
        self.vm.send_line(line);
    }

    pub fn undo(&mut self, out: &mut Vec<Update>) {
        out.push(Update::Line("Undo".into(), LineKind::Command));
        self.vm.send(Input::Undo);
    }

    pub fn save_done(&mut self, ok: bool) {
        self.vm.save_done(ok);
    }

    /// Whether the player could examine `word` now (asked of a copy of
    /// the story, so nothing changes). Not the room itself, which would
    /// only describe it again.
    pub fn can_examine(&self, word: &str) -> bool {
        let room_noun = self
            .room
            .and_then(|r| self.nouns.get((r as usize).checked_sub(1)?));
        room_noun.is_none_or(|n| !n.eq_ignore_ascii_case(word)) && self.vm.can_examine(word)
    }

    /// The verbs, from a list of common ones, that would do something to
    /// `noun` now: tried on copies of the story. As menu labels and
    /// commands.
    pub fn verbs_for(&self, noun: &str) -> Vec<(&'static str, String)> {
        const VERBS: [(&str, &str); 24] = [
            ("Take", "take"),
            ("Drop", "drop"),
            ("Wear", "wear"),
            ("Take Off", "remove"),
            ("Open", "open"),
            ("Close", "close"),
            ("Eat", "eat"),
            ("Drink", "drink"),
            ("Read", "read"),
            ("Search", "search"),
            ("Look Under", "look under"),
            ("Climb", "climb"),
            ("Enter", "enter"),
            ("Sit On", "sit on"),
            ("Lie On", "lie on"),
            ("Push", "push"),
            ("Pull", "pull"),
            ("Turn", "turn"),
            ("Move", "move"),
            ("Touch", "touch"),
            ("Smell", "smell"),
            ("Listen To", "listen to"),
            ("Wake", "wake"),
            ("Kiss", "kiss"),
        ];
        let idle = self.vm.idle_state();
        // Several verbs may do the same ("pull pear" picks it too): keep
        // the first.
        let mut seen = Vec::new();
        VERBS
            .iter()
            .map(|(label, verb)| (*label, format!("{verb} {noun}")))
            .filter(|(_, cmd)| match self.vm.outcome(cmd, &idle) {
                Some(o) if !seen.contains(&o) => {
                    seen.push(o);
                    true
                }
                _ => false,
            })
            .collect()
    }

    /// The score, and the most the story says it can reach.
    pub fn score(&self) -> (u16, u16) {
        self.vm.score()
    }

    fn queue(&mut self, cmd: &str, reply: Reply) {
        self.pending.push_back((cmd.to_string(), reply));
    }

    /// Answer the story's request for a saved game, `None` for none.
    /// Whether the save was taken up.
    pub fn restore(&mut self, save: Option<&Save>) -> bool {
        if !self.vm.load_done(save.map(|s| &s.bytes[..])) {
            return false;
        }
        let Some(save) = save else { return false };
        // The story's reply to "restore" is only the room's name: hide it
        // and describe the room in full instead.
        self.hidden = 1;
        if !save.pictures.is_empty() {
            self.room_pictures = save.pictures.clone();
        }
        self.visited.extend(save.visited.iter().copied());
        self.names.extend(save.names.clone());
        self.saved_room = save.room;
        // A saved game brings back the description mode it was saved in.
        if self.verbose {
            self.queue("verbose", Reply::Hidden);
        }
        self.queue("look", Reply::Shown);
        true
    }

    /// The game as it is now, for saving.
    pub fn snapshot(&self, kind: saves::Kind, bytes: Option<Vec<u8>>) -> Option<Save> {
        let room = self.room;
        Some(Save {
            time: saves::now(),
            kind,
            score: self.score(),
            room,
            title: self.room_title.clone(),
            visited: self.visited.clone(),
            pictures: self.room_pictures.clone(),
            names: self.names.clone(),
            bytes: match bytes {
                Some(b) => b,
                None => self.vm.saved_game()?,
            },
        })
    }

    /// The picture of the room a save was made in.
    pub fn save_picture(&mut self, save: &Save) -> Option<Rc<Picture>> {
        let name = save.pictures.get(&save.room?)?.clone();
        self.picture(&name)
    }

    /// Save on arriving in another room.
    fn autosave(&mut self, out: &mut Vec<Update>) {
        let Some(dir) = &self.saves else { return };
        if self.room.is_none() || self.room == self.saved_room {
            return;
        }
        self.saved_room = self.room;
        let Some(save) = self.snapshot(saves::Kind::Auto, None) else {
            return;
        };
        if let Err(e) = saves::store(dir, &save) {
            out.push(Update::Line(e, LineKind::Note));
        }
    }

    // ------------------------------------------------------------------
    // Items

    /// The object's noun, led by its first adjective ("blue dress"), which
    /// also tells the parser which of two alike things is meant.
    fn noun(&self, o: &Object) -> String {
        self.nouns
            .get(o.id as usize - 1)
            .cloned()
            .unwrap_or_else(|| format!("object {}", o.id))
    }

    fn name(&self, world: &World, o: &Object) -> String {
        let noun = self.noun(o);
        let adjective = world
            .adjectives(o.id)
            .first()
            .and_then(|&a| self.adjectives.get(a as usize));
        match adjective {
            Some(a) => format!("{a} {noun}"),
            None => noun,
        }
    }

    fn items(&self, list: Vec<Object>) -> Vec<Item> {
        let world = World::new(&self.vm);
        list.iter()
            .map(|o| Item {
                id: o.id,
                name: self.name(&world, o),
                noun: self.noun(o),
            })
            .collect()
    }

    pub fn carried(&self) -> Vec<Item> {
        self.items(World::new(&self.vm).carried())
    }

    pub fn worn(&self) -> Vec<Item> {
        self.items(World::new(&self.vm).worn())
    }

    pub fn here(&self) -> Vec<Item> {
        match self.room {
            Some(r) => self.items(World::new(&self.vm).in_room(r as u16)),
            None => Vec::new(),
        }
    }

    // ------------------------------------------------------------------
    // Text

    fn add_text(&mut self, t: &str, out: &mut Vec<Update>) {
        self.partial.push_str(t);
        while let Some(i) = self.partial.find('\n') {
            let line: String = self.partial.drain(..=i).collect();
            self.add_line(line.trim_end_matches('\n'), out);
        }
    }

    fn end_of_output(&mut self, out: &mut Vec<Update>) {
        let rest = std::mem::take(&mut self.partial);
        self.add_line(&rest, out);
    }

    fn add_line(&mut self, raw: &str, out: &mut Vec<Update>) {
        let text = tidy(raw);
        if text.is_empty() || text == ">" {
            return;
        }
        let text = text.strip_prefix("> ").unwrap_or(&text).to_string();
        let heading = (self.expect_heading || looks_like_heading(raw)) && is_title(&text);
        self.expect_heading = false;
        if heading {
            self.room_title = text.clone();
            if let Some(r) = self.room {
                self.names.insert(r, text.clone());
            }
        }
        out.push(Update::Line(
            text,
            if heading {
                LineKind::Heading
            } else {
                LineKind::Normal
            },
        ));
    }
}

/// Collapse runs of spaces and drop spaces before punctuation; the
/// story's text was laid out for a different renderer.
pub fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        // The prompt is "> " followed by a backspace.
        if c == '\x08' {
            out.pop();
            continue;
        }
        if c.is_control() {
            continue;
        }
        if c == ' ' && out.ends_with(' ') {
            continue;
        }
        if matches!(c, '.' | ',' | ';' | ':' | '!' | '?')
            && out.ends_with(' ')
            && !out.trim().is_empty()
        {
            out.pop();
        }
        out.push(c);
    }
    out.trim().to_string()
}

/// Room names are printed on a line of their own, ending in a space.
/// "hole" → "Hole".
fn capitalise(word: &str) -> String {
    let mut c = word.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

fn looks_like_heading(raw: &str) -> bool {
    raw.ends_with(' ') && !raw.trim().is_empty()
}

fn is_title(t: &str) -> bool {
    t.len() <= 40
        && t.chars().next().is_some_and(|c| c.is_uppercase())
        && !t.ends_with(['.', '!', '?', ',', ':', '"', '\''])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidies_spacing() {
        assert_eq!(tidy("You see a box ."), "You see a box.");
        assert_eq!(
            tidy("a red cup,    and a spoon."),
            "a red cup, and a spoon."
        );
        assert_eq!(tidy("Old Hall "), "Old Hall");
        assert_eq!(tidy("> \x08"), ">");
    }

    #[test]
    fn spots_headings() {
        assert!(looks_like_heading("Old Hall ") && is_title("Old Hall"));
        assert!(!is_title("You are in an old hall."));
    }
}
