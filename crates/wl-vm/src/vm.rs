//! The Magnetic Scrolls virtual machine: the subset of the 68000 that the
//! games use, plus the A-line traps through which the story talks to its
//! host, and F-line "link" shortcuts.
//!
//! This is a port of `emu.c` from Magnetic (Niclas Karlsson, David Kinder,
//! Stefan Meier, Paul David Doherty; GPL-2.0-or-later), restricted to the
//! version-4 ("Magnetic Windows") games. Quirks of the original emulation
//! are kept on purpose: the story code was only ever tested against them.
//!
//! Unlike the original, nothing blocks. When the story wants input, a save
//! or a load, [`Vm::run`] returns a [`Status`]; the host answers through
//! [`Vm::send_line`], [`Vm::save_done`] or [`Vm::load_done`] and calls
//! `run` again.

use std::collections::VecDeque;

use crate::story::Story;

/// Something the story asked the host to do or show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Text(String),
    /// Show the picture with this archive name.
    Picture(String),
    /// A0E3 with D1 = D6 = 0: the original turned the picture off.
    PictureOff,
    /// The player is now in `room`; these are its exits.
    Location {
        room: u8,
        exits: Vec<Exit>,
    },
    /// The exits of `room` changed (a way opened or closed).
    ExitsChanged {
        room: u8,
        exits: Vec<Exit>,
    },
    /// A Magnetic Windows request not yet understood: type and data.
    Unknown {
        kind: u8,
        data: Vec<u8>,
    },
    /// Open one of the Magnetic Windows panels.
    OpenWindow(Window),
    Music(String),
    MusicStop,
    /// The game restarted from the beginning.
    Restarted,
}

/// One way out of a room, as the story reports it to the compass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exit {
    pub direction: Direction,
    pub room: u8,
}

/// Directions as numbered by the story. 0–7 run clockwise from north,
/// the same order as the map tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    North,
    NorthEast,
    East,
    SouthEast,
    South,
    SouthWest,
    West,
    NorthWest,
    Up,
    Down,
    In,
    Out,
    Other(u8),
}

impl Direction {
    pub fn from_code(c: u8) -> Self {
        use Direction::*;
        match c {
            0 => North,
            1 => NorthEast,
            2 => East,
            3 => SouthEast,
            4 => South,
            5 => SouthWest,
            6 => West,
            7 => NorthWest,
            8 => Up,
            9 => Down,
            10 => In,
            11 => Out,
            n => Other(n),
        }
    }

    /// The command that walks this way.
    pub fn command(self) -> &'static str {
        use Direction::*;
        match self {
            North => "n",
            NorthEast => "ne",
            East => "e",
            SouthEast => "se",
            South => "s",
            SouthWest => "sw",
            West => "w",
            NorthWest => "nw",
            Up => "u",
            Down => "d",
            In => "in",
            Out => "out",
            Other(_) => "",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    CarriedItems,
    RoomItems,
    Map,
    Compass,
    Hints,
    Other(u8),
}

/// Why [`Vm::run`] returned.
/// What a command did: see [`Vm::outcome`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    printed: Vec<u16>,
    state: (Vec<u8>, (u16, u16)),
}

/// See [`Vm::idle_state`].
pub struct IdleState(Option<(Vec<u8>, (u16, u16))>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The instruction budget ran out; call `run` again.
    Running,
    /// The story waits for a line of input.
    NeedLine,
    /// The story wants these bytes saved; answer with [`Vm::save_done`].
    Save(Vec<u8>),
    /// The story wants a saved game of this size; answer with [`Vm::load_done`].
    Load(usize),
    /// The story ended.
    Stopped,
    /// The emulation hit something it cannot do.
    Fault(String),
}

/// What the host typed.
#[derive(Debug, Clone)]
pub enum Input {
    Line(String),
    /// Take back the last move.
    Undo,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Loc {
    /// Byte offset into the register file (D0–D7 then A0–A7, big-endian).
    Reg(usize),
    Mem(u32),
    /// The emulator's scratch bytes (`tmparg`).
    Tmp(usize),
}

impl Loc {
    fn add(self, n: i64) -> Loc {
        match self {
            Loc::Reg(o) => Loc::Reg((o as i64 + n) as usize),
            Loc::Mem(a) => Loc::Mem((a as i64 + n) as u32),
            Loc::Tmp(o) => Loc::Tmp((o as i64 + n) as usize),
        }
    }
}

/// `reg_align`: point at the low byte/word of a 32-bit big-endian value.
fn align(l: Loc, size: u8) -> Loc {
    match size {
        0 => l.add(3),
        1 => l.add(2),
        _ => l,
    }
}

#[derive(Clone)]
enum Pending {
    None,
    Save,
    Load { addr: u32, size: usize },
}

#[derive(Clone)]
pub struct Vm {
    /// Shared, so that a copy of the machine (see [`Vm::probe`]) is cheap.
    story: std::sync::Arc<Story>,
    mem: Vec<u8>,
    regs: [u8; 64],
    tmp: [u8; 4],
    pc: u32,
    zflag: bool,
    nflag: bool,
    cflag: bool,
    vflag: bool,
    byte1: u8,
    byte2: u8,
    regnr: u8,
    admode: u8,
    opsize: u8,
    arg1: Loc,
    arg2: Loc,
    arg1i: u32,
    is_reversible: bool,
    quick_flag: bool,
    running: bool,
    icount: u64,
    rseed: u32,

    properties: u16,
    /// The adjective lists, as last passed to the dictionary lookup.
    adjectives: Option<u16>,
    fl_sub: u16,
    fl_tab: u16,
    fl_size: u16,
    fp_tab: u16,
    fp_size: u16,

    // char_out / write_string state
    lastchar: u8,
    big: bool,
    period: bool,
    string_offset: u32,
    string_mask: u8,

    restart: Vec<u8>,
    undo: [Vec<u8>; 2],
    undo_regs: [[u32; 18]; 2],
    undo_stat: [bool; 2],

    input: VecDeque<u8>,
    undo_requested: bool,
    pending: Pending,
    status: Option<Status>,
    fault: Option<String>,
    events: Vec<Event>,
    text: String,
    /// Numbers of the messages printed since the last input.
    printed: Vec<u16>,
}

const UNDO_OK: &str = "\n[Previous turn undone.]";
const UNDO_FAIL: &str = "\n[You can't \"undo\" what hasn't been done!]";

impl Vm {
    pub fn new(story: Story, seed: u32) -> Self {
        let mem = story.code.clone();
        let restart = mem[..story.undo_size].to_vec();
        let undo = [vec![0; story.undo_size], vec![0; story.undo_size]];
        let mut vm = Vm {
            story: std::sync::Arc::new(story),
            mem,
            regs: [0; 64],
            tmp: [0; 4],
            pc: 0,
            zflag: false,
            nflag: false,
            cflag: false,
            vflag: false,
            byte1: 0,
            byte2: 0,
            regnr: 0,
            admode: 0,
            opsize: 0,
            arg1: Loc::Tmp(0),
            arg2: Loc::Tmp(0),
            arg1i: 0,
            is_reversible: false,
            quick_flag: false,
            running: true,
            icount: 0,
            rseed: seed,
            properties: 0,
            adjectives: None,
            fl_sub: 0,
            fl_tab: 0,
            fl_size: 0,
            fp_tab: 0,
            fp_size: 0,
            lastchar: 0,
            big: false,
            period: false,
            string_offset: 0,
            string_mask: 0,
            restart,
            undo,
            undo_regs: [[0; 18]; 2],
            undo_stat: [false; 2],
            input: VecDeque::new(),
            undo_requested: false,
            pending: Pending::None,
            status: None,
            fault: None,
            events: Vec::new(),
            text: String::new(),
            printed: Vec::new(),
        };
        vm.reset_cpu();
        vm
    }

    fn reset_cpu(&mut self) {
        self.regs = [0; 64];
        self.write_reg(15, 2, 0xfffe); // stack pointer, -2 due to MS-DOS segments
        self.pc = 0;
        self.zflag = false;
        self.nflag = false;
        self.cflag = false;
        self.vflag = false;
        self.icount = 0;
        self.running = true;
    }

    // ---------------------------------------------------------------
    // Host interface
    // ---------------------------------------------------------------

    /// Run up to `budget` instructions.
    pub fn run(&mut self, budget: usize) -> Status {
        if !matches!(self.pending, Pending::None) {
            return Status::Fault("run() called while a save/load is unanswered".into());
        }
        for _ in 0..budget {
            if !self.running {
                self.flush_text();
                return Status::Stopped;
            }
            self.step();
            if let Some(f) = self.fault.take() {
                self.running = false;
                self.flush_text();
                return Status::Fault(f);
            }
            if let Some(s) = self.status.take() {
                self.flush_text();
                return s;
            }
        }
        self.flush_text();
        Status::Running
    }

    /// Events produced since the last call.
    pub fn take_events(&mut self) -> Vec<Event> {
        self.flush_text();
        std::mem::take(&mut self.events)
    }

    pub fn send(&mut self, input: Input) {
        self.printed.clear();
        match input {
            Input::Line(s) => {
                self.input
                    .extend(s.bytes().filter(|&b| b != b'\n' && b != 0 && b < 0x80));
                self.input.push_back(b'\n');
            }
            Input::Undo => self.undo_requested = true,
        }
    }

    /// Numbers of the story's messages printed since the last input.
    pub fn printed(&self) -> &[u16] {
        &self.printed
    }

    /// Try `line` on a copy of the machine, leaving this one as it is:
    /// what the story would print, and the numbers of its messages.
    /// `None` if the copy does not come back to the prompt soon, or wants
    /// to save, load or stop.
    pub fn probe(&self, line: &str) -> Option<(String, Vec<u16>)> {
        let mut copy = self.attempt(line)?;
        let text = copy
            .take_events()
            .into_iter()
            .filter_map(|e| match e {
                Event::Text(t) => Some(t),
                _ => None,
            })
            .collect();
        Some((text, copy.printed))
    }

    /// A copy of the machine that has run `line`, up to its next prompt,
    /// with the events of that turn.
    fn attempt(&self, line: &str) -> Option<Vm> {
        let mut copy = self.clone();
        copy.events.clear();
        copy.text.clear();
        copy.send_line(line);
        for _ in 0..50 {
            match copy.run(100_000) {
                Status::Running => {}
                Status::NeedLine => return Some(copy),
                _ => return None,
            }
        }
        None
    }

    /// What "look" says in `room`, tried on a copy of the machine with the
    /// player put there. Only while the story waits for a line.
    pub fn look_in(&self, room: u16) -> Option<String> {
        let at = self.story.location;
        let mut copy = self.clone();
        copy.mem.get_mut(at..at + 2)?.copy_from_slice(&room.to_be_bytes());
        let mut after = copy.attempt("look")?;
        Some(
            after
                .take_events()
                .into_iter()
                .filter_map(|e| match e {
                    Event::Text(t) => Some(t),
                    _ => None,
                })
                .collect(),
        )
    }

    /// What can be seen of the game's state: where each thing is and its
    /// flags (not, say, whether it has been looked at), and the score.
    fn state(&self) -> (Vec<u8>, (u16, u16)) {
        let world = crate::World::new(self);
        let things = world
            .objects()
            .flat_map(|o| {
                let [a, b] = o.parent.to_be_bytes();
                [a, b, o.flags]
            })
            .collect();
        (things, self.score())
    }

    /// Whether `line` would do something, tried on a copy of the machine:
    /// change where things are, the score or the room, or get a reply that
    /// is not one of the story's stock refusals. `idle` is the state after
    /// a command that does nothing but let time pass, see
    /// [`Vm::idle_state`].
    pub fn does_something(&self, line: &str, idle: &IdleState) -> bool {
        self.outcome(line, idle).is_some()
    }

    /// What `line` would do, as [`Vm::does_something`] tells; `None` if
    /// nothing. Two commands with equal outcomes do the same.
    pub fn outcome(&self, line: &str, idle: &IdleState) -> Option<Outcome> {
        let after = self.attempt(line)?;
        let state = after.state();
        let moved = after
            .events
            .iter()
            .any(|e| matches!(e, Event::Location { .. }));
        let changed = state != self.state() && Some(&state) != idle.0.as_ref();
        let printed = after.printed;
        // A stock refusal may be part of a reply that does something, but a
        // reply that says nothing is no use, whatever it changed.
        let silent = printed.iter().all(|m| self.story.framing.contains(m));
        let refused = printed
            .iter()
            .any(|m| self.story.refusals.contains(m) || self.story.failures.contains(m));
        (moved || (!silent && (changed || !refused))).then_some(Outcome { printed, state })
    }

    /// The state after one turn of waiting, to tell what a command does
    /// from what time does.
    pub fn idle_state(&self) -> IdleState {
        IdleState(self.attempt("wait").map(|v| v.state()))
    }

    /// The bytes the story's own "save" would write now, taken from a copy
    /// of the machine, so the game (its turn, its undo) does not change.
    /// Only while the story waits for a line.
    pub fn saved_game(&self) -> Option<Vec<u8>> {
        let mut copy = self.clone();
        copy.events.clear();
        copy.text.clear();
        copy.send_line("save");
        for _ in 0..50 {
            match copy.run(100_000) {
                Status::Running => {}
                Status::Save(bytes) => return Some(bytes),
                _ => return None,
            }
        }
        None
    }

    /// Whether "examine `word`" would describe something, tried on a copy
    /// of the machine.
    pub fn can_examine(&self, word: &str) -> bool {
        self.probe(&format!("examine {word}"))
            .is_some_and(|(_, printed)| !printed.iter().any(|m| self.story.refusals.contains(m)))
    }

    pub fn send_line(&mut self, line: &str) {
        self.send(Input::Line(line.to_string()));
    }

    /// Answer a [`Status::Save`]: whether the save worked.
    pub fn save_done(&mut self, ok: bool) {
        if let Pending::Save = self.pending {
            self.write_reg(7, 0, if ok { 0 } else { 1 });
            self.pending = Pending::None;
        }
    }

    /// Answer a [`Status::Load`] with the saved bytes, or `None` on failure.
    /// Whether the bytes were taken (they must be of the size asked for).
    pub fn load_done(&mut self, data: Option<&[u8]>) -> bool {
        if let Pending::Load { addr, size } = self.pending {
            let ok = match data {
                Some(d) if d.len() == size => {
                    for (i, &b) in d.iter().enumerate() {
                        self.wmem(addr.wrapping_add(i as u32), b);
                    }
                    true
                }
                _ => false,
            };
            self.write_reg(7, 0, if ok { 0 } else { 1 });
            self.pending = Pending::None;
            return ok;
        }
        false
    }

    /// The VM's memory, for inspecting game state.
    pub fn memory(&self) -> &[u8] {
        &self.mem
    }

    /// The player's score and the most it can reach.
    pub fn score(&self) -> (u16, u16) {
        let at = self.story.score;
        let v = self
            .mem
            .get(at..at + 2)
            .map_or(0, |b| u16::from_be_bytes([b[0], b[1]]));
        (v, self.story.max_score)
    }

    /// Debugging aid: change story memory.
    pub fn memory_mut(&mut self) -> &mut [u8] {
        &mut self.mem
    }

    /// Address of the object property table (14 bytes per object).
    pub fn properties(&self) -> u16 {
        self.properties
    }

    /// Address of the adjective lists: for noun word n, the n-th list of
    /// bytes (adjective word index + 4), each ending in 0. Known once the
    /// story has parsed a command.
    pub fn adjective_table(&self) -> Option<u16> {
        self.adjectives
    }

    /// Objects 1..=n have a property record of their own.
    pub fn object_table_size(&self) -> u16 {
        self.fp_size
    }

    /// The story's dictionary (it can change while playing).
    pub fn dictionary(&self) -> &[u8] {
        &self.story.dict
    }

    pub fn instruction_count(&self) -> u64 {
        self.icount
    }

    // ---------------------------------------------------------------
    // Memory and registers
    // ---------------------------------------------------------------

    fn fatal(&mut self, msg: impl Into<String>) {
        if self.fault.is_none() {
            self.fault = Some(format!("{} (pc={:05x})", msg.into(), self.pc));
        }
    }

    fn rmem(&mut self, a: u32) -> u8 {
        match self.mem.get(a as usize) {
            Some(&b) => b,
            None => {
                self.fatal(format!("read outside memory at {a:x}"));
                0
            }
        }
    }

    fn wmem(&mut self, a: u32, v: u8) {
        match self.mem.get_mut(a as usize) {
            Some(b) => *b = v,
            None => self.fatal(format!("write outside memory at {a:x}")),
        }
    }

    fn rb(&mut self, l: Loc) -> u8 {
        match l {
            Loc::Reg(o) => self.regs.get(o).copied().unwrap_or(0),
            Loc::Tmp(o) => self.tmp.get(o).copied().unwrap_or(0),
            Loc::Mem(a) => self.rmem(a),
        }
    }

    fn wb(&mut self, l: Loc, v: u8) {
        match l {
            Loc::Reg(o) => {
                if let Some(b) = self.regs.get_mut(o) {
                    *b = v
                }
            }
            Loc::Tmp(o) => {
                if let Some(b) = self.tmp.get_mut(o) {
                    *b = v
                }
            }
            Loc::Mem(a) => self.wmem(a, v),
        }
    }

    fn read_w(&mut self, l: Loc) -> u16 {
        (self.rb(l) as u16) << 8 | self.rb(l.add(1)) as u16
    }

    fn read_l(&mut self, l: Loc) -> u32 {
        (self.read_w(l) as u32) << 16 | self.read_w(l.add(2)) as u32
    }

    fn write_w(&mut self, l: Loc, v: u16) {
        self.wb(l, (v >> 8) as u8);
        self.wb(l.add(1), v as u8);
    }

    fn write_l(&mut self, l: Loc, v: u32) {
        self.write_w(l, (v >> 16) as u16);
        self.write_w(l.add(2), v as u16);
    }

    fn mw(&mut self, a: u32) -> u16 {
        self.read_w(Loc::Mem(a))
    }

    fn read_reg(&self, i: usize, s: u8) -> u32 {
        let r = &self.regs[i * 4..i * 4 + 4];
        match s {
            0 => r[3] as u32,
            1 => u16::from_be_bytes([r[2], r[3]]) as u32,
            _ => u32::from_be_bytes([r[0], r[1], r[2], r[3]]),
        }
    }

    fn write_reg(&mut self, i: usize, s: u8, v: u32) {
        let r = &mut self.regs[i * 4..i * 4 + 4];
        match s {
            0 => r[3] = v as u8,
            1 => r[2..4].copy_from_slice(&(v as u16).to_be_bytes()),
            _ => r.copy_from_slice(&v.to_be_bytes()),
        }
    }

    fn push(&mut self, v: u32) {
        let sp = self.read_reg(15, 2).wrapping_sub(4);
        self.write_reg(15, 2, sp);
        self.write_l(Loc::Mem(sp), v);
    }

    fn pop(&mut self) -> u32 {
        let sp = self.read_reg(15, 2);
        let v = self.read_l(Loc::Mem(sp));
        self.write_reg(15, 2, sp.wrapping_add(4));
        v
    }

    fn rand(&mut self) -> u32 {
        self.rseed = self.rseed.wrapping_mul(1103515245).wrapping_add(12345);
        self.rseed & 0x7fff_ffff
    }

    // ---------------------------------------------------------------
    // Text output
    // ---------------------------------------------------------------

    fn putchar(&mut self, c: u8) {
        self.text.push(c as char);
    }

    fn put_str(&mut self, s: &str) {
        self.text.push_str(s);
    }

    fn flush_text(&mut self) {
        if !self.text.is_empty() {
            let t = std::mem::take(&mut self.text);
            self.events.push(Event::Text(t));
        }
    }

    fn event(&mut self, e: Event) {
        self.flush_text();
        self.events.push(e);
    }

    /// `char_out`: the story's character filter (capitalisation, spacing).
    fn char_out(&mut self, c: u8) {
        if c == 0xff {
            self.big = true;
            return;
        }
        let mut c = c & 0x7f;
        if self.read_reg(3, 0) != 0 {
            // Status line characters; Magnetic Windows has no status line.
            return;
        }
        if c == 0x5e {
            c = 0x0a;
        }
        if c == 0x40 {
            if self.read_reg(2, 0) != 0 {
                return;
            }
            c = 0x73;
        }
        if c.is_ascii_alphabetic() {
            if self.big {
                c &= 0xdf;
                self.big = false;
            }
            if self.period {
                self.char_out(0x20);
            }
        }
        self.period = false;
        if c == 0x20 && self.lastchar == 0x0a {
            return;
        }
        if matches!(c, b'.' | b'?' | b'!' | b'\n') {
            self.big = true;
        } else if c == b'"' {
            self.big = false;
        }
        if (c == 0x20 || c == 0x0a) && c == self.lastchar {
            return;
        }
        if c == 0x7e {
            c = 0x0a;
            if self.lastchar != 0x0a {
                self.char_out(0x0a);
            }
        }
        self.lastchar = c;
        if c == 0x5f {
            c = 0x20;
        }
        if matches!(c, b'.' | b',' | b';' | b':' | b'!' | b'?') {
            self.period = true;
        }
        self.putchar(c);
    }

    /// Decode and print a compressed string (A0F8). With C set, continue
    /// the previous string after an `@` break.
    fn write_string(&mut self) {
        let table = self.story.decode_table;
        let tw = |s: &Story, at: usize| -> u16 {
            u16::from_be_bytes([
                s.strings.get(table + at).copied().unwrap_or(0),
                s.strings.get(table + at + 1).copied().unwrap_or(0),
            ])
        };
        let (mut offset, mut mask);
        if !self.cflag {
            let ptr = self.read_reg(0, 1) as u16;
            self.printed.push(ptr);
            if ptr == 0 {
                offset = 0;
            } else {
                offset = tw(&self.story, 0x100 + 2 * ptr as usize) as u32;
                let split = tw(&self.story, 0x100);
                if split != 0 && ptr >= split {
                    offset += self.story.string_split;
                }
            }
            mask = 1u8;
        } else {
            offset = self.string_offset;
            mask = self.string_mask;
        }
        let mut c;
        loop {
            c = 0u8;
            while c < 0x80 {
                let Some(&b) = self.story.strings.get(offset as usize) else {
                    self.fatal("string offset out of range");
                    return;
                };
                let at = if b & mask != 0 {
                    0x80 + c as usize
                } else {
                    c as usize
                };
                c = self.story.strings[table + at];
                mask <<= 1;
                if mask == 0 {
                    mask = 1;
                    offset += 1;
                }
            }
            c &= 0x7f;
            let more = c != 0 && (c != 0x40 || self.lastchar != 0x20);
            if more {
                self.char_out(c);
            } else {
                break;
            }
        }
        self.cflag = c != 0;
        if c != 0 {
            self.string_offset = offset;
            self.string_mask = mask;
        }
    }

    // ---------------------------------------------------------------
    // Undo
    // ---------------------------------------------------------------

    fn save_undo(&mut self) {
        self.undo.swap(0, 1);
        self.undo_regs.swap(0, 1);
        let n = self.story.undo_size;
        self.undo[1].copy_from_slice(&self.mem[..n]);
        for i in 0..8 {
            self.undo_regs[1][i] = self.read_reg(i, 2);
            self.undo_regs[1][8 + i] = self.read_reg(8 + i, 2);
        }
        self.undo_regs[1][16] = self.icount as u32;
        self.undo_regs[1][17] = self.pc;
        self.undo_stat[0] = self.undo_stat[1];
        self.undo_stat[1] = true;
    }

    fn do_undo(&mut self) -> bool {
        if !self.undo_stat[0] {
            return false;
        }
        self.undo_stat = [false, false];
        let n = self.story.undo_size;
        let snapshot = self.undo[0].clone();
        self.mem[..n].copy_from_slice(&snapshot);
        for i in 0..16 {
            let v = self.undo_regs[0][i];
            self.write_reg(i, 2, v);
        }
        self.icount = self.undo_regs[0][16] as u64;
        self.pc = self.undo_regs[0][17];
        true
    }

    /// `ms_getchar`: next input character, `Some(0)` for undo, or `None`
    /// when the host has to supply a line first.
    fn getchar(&mut self) -> Option<u8> {
        if self.undo_requested {
            self.undo_requested = false;
            self.input.clear();
            return Some(0);
        }
        self.input.pop_front()
    }

    // ---------------------------------------------------------------
    // Operand decoding
    // ---------------------------------------------------------------

    fn set_info(&mut self, b: u8) {
        self.regnr = b & 7;
        self.admode = (b >> 3) & 7;
        self.opsize = b >> 6;
    }

    fn read_word(&mut self) {
        self.byte1 = self.rmem(self.pc);
        self.byte2 = self.rmem(self.pc.wrapping_add(1));
        self.pc = self.pc.wrapping_add(2);
    }

    fn set_arg1(&mut self) {
        self.is_reversible = true;
        let r = self.regnr as usize;
        match self.admode {
            0 => {
                self.arg1 = align(Loc::Reg(r * 4), self.opsize);
                self.is_reversible = false;
            }
            1 => {
                self.arg1 = align(Loc::Reg(32 + r * 4), self.opsize);
                self.is_reversible = false;
            }
            2 => self.arg1i = self.read_reg(8 + r, 2),
            3 => {
                self.arg1i = self.read_reg(8 + r, 2);
                let v = self.arg1i.wrapping_add(1 << self.opsize);
                self.write_reg(8 + r, 2, v);
            }
            4 => {
                let v = self.read_reg(8 + r, 2).wrapping_sub(1 << self.opsize);
                self.write_reg(8 + r, 2, v);
                self.arg1i = v;
            }
            5 => {
                let d = self.mw(self.pc) as i16;
                self.arg1i = self.read_reg(8 + r, 2).wrapping_add(d as i32 as u32);
                self.pc = self.pc.wrapping_add(2);
            }
            6 => {
                let (b1, b2) = (self.byte1, self.byte2);
                self.read_word();
                let mut a = self
                    .read_reg(8 + r, 2)
                    .wrapping_add(self.byte2 as i8 as i32 as u32);
                let idx = (self.byte1 >> 4) as usize;
                if self.byte1 & 0x08 != 0 {
                    a = a.wrapping_add(self.read_reg(idx, 2));
                } else {
                    a = a.wrapping_add(self.read_reg(idx, 1) as u16 as i16 as i32 as u32);
                }
                self.arg1i = a;
                self.byte1 = b1;
                self.byte2 = b2;
            }
            7 => match self.regnr {
                0 => {
                    self.arg1i = self.mw(self.pc) as u32;
                    self.pc = self.pc.wrapping_add(2);
                }
                1 => {
                    self.arg1i = self.read_l(Loc::Mem(self.pc));
                    self.pc = self.pc.wrapping_add(4);
                }
                2 => {
                    self.arg1i = (self.mw(self.pc) as i16 as i32 as u32).wrapping_add(self.pc);
                    self.pc = self.pc.wrapping_add(2);
                }
                3 => {
                    let l1c = self.rmem(self.pc);
                    let idx = (l1c >> 4) as usize;
                    let mut a = if l1c & 0x08 != 0 {
                        self.pc.wrapping_add(self.read_reg(idx, 2))
                    } else {
                        self.pc
                            .wrapping_add(self.read_reg(idx, 1) as u16 as i16 as i32 as u32)
                    };
                    let d = self.rmem(self.pc.wrapping_add(1));
                    self.pc = self.pc.wrapping_add(2);
                    a = a.wrapping_add(d as i8 as i32 as u32);
                    self.arg1i = a;
                }
                4 => {
                    self.arg1i = self.pc;
                    if self.opsize == 0 {
                        self.arg1i += 1;
                    }
                    self.pc = self.pc.wrapping_add(2);
                    if self.opsize == 2 {
                        self.pc = self.pc.wrapping_add(2);
                    }
                }
                _ => {}
            },
            _ => unreachable!(),
        }
        if self.is_reversible {
            self.arg1 = Loc::Mem(self.arg1i);
        }
    }

    fn set_arg2_nosize(&mut self, use_dx: bool, b: u8) {
        let base = if use_dx { 0 } else { 32 };
        self.arg2 = Loc::Reg(base + (((b & 0x0e) as usize) << 1));
    }

    fn set_arg2(&mut self, use_dx: bool, b: u8) {
        self.set_arg2_nosize(use_dx, b);
        self.arg2 = align(self.arg2, self.opsize);
    }

    fn swap_args(&mut self) {
        std::mem::swap(&mut self.arg1, &mut self.arg2);
    }

    fn get_arg(&mut self) {
        self.set_info(self.byte2);
        self.arg2 = Loc::Mem(self.pc);
        self.pc = self.pc.wrapping_add(2);
        if self.opsize == 2 {
            self.pc = self.pc.wrapping_add(2);
        }
        if self.opsize == 0 {
            self.arg2 = self.arg2.add(1);
        }
        self.set_arg1();
    }

    fn set_flags(&mut self) {
        self.zflag = false;
        self.nflag = false;
        match self.opsize {
            0 => {
                let v = self.rb(self.arg1);
                self.nflag = v > 127;
                self.zflag = v == 0;
            }
            1 => {
                let v = self.read_w(self.arg1);
                self.zflag = v == 0;
                self.nflag = v >> 15 != 0;
            }
            2 => {
                let v = self.read_l(self.arg1);
                self.zflag = v == 0;
                self.nflag = v >> 31 != 0;
            }
            _ => {}
        }
    }

    fn condition(&self, b: u8) -> bool {
        let (z, c, n, v) = (self.zflag, self.cflag, self.nflag, self.vflag);
        match b & 0x0f {
            0 => true,
            1 => false,
            2 => !(z || c),
            3 => z || c,
            4 => !c,
            5 => c,
            6 => !z,
            7 => z,
            8 => !v,
            9 => v,
            10 | 12 => !n,
            11 | 13 => n,
            14 => !(z || n),
            _ => z || n,
        }
    }

    fn branch(&mut self, b: u8) {
        if b == 0 {
            let d = self.mw(self.pc) as i16;
            self.pc = self.pc.wrapping_add(d as i32 as u32);
        } else {
            self.pc = self.pc.wrapping_add(b as i8 as i32 as u32);
        }
    }

    // ---------------------------------------------------------------
    // ALU
    // ---------------------------------------------------------------

    fn do_add(&mut self, adda: bool) {
        let (a1, a2) = (self.arg1, self.arg2);
        if adda {
            let add = match self.opsize {
                0 => self.rb(a2) as i8 as i32 as u32,
                1 => self.read_w(a2) as i16 as i32 as u32,
                2 => self.read_l(a2),
                _ => return,
            };
            let v = self.read_l(a1).wrapping_add(add);
            self.write_l(a1, v);
        } else {
            self.cflag = false;
            match self.opsize {
                0 => {
                    let (x, y) = (self.rb(a1), self.rb(a2));
                    let r = x.wrapping_add(y);
                    self.wb(a1, r);
                    // Re-read: source and destination may be the same.
                    self.cflag = self.rb(a2) > r;
                }
                1 => {
                    let (x, y) = (self.read_w(a1), self.read_w(a2));
                    let r = x.wrapping_add(y);
                    self.write_w(a1, r);
                    self.cflag = self.read_w(a2) > r;
                }
                2 => {
                    let (x, y) = (self.read_l(a1), self.read_l(a2));
                    let r = x.wrapping_add(y);
                    self.write_l(a1, r);
                    self.cflag = self.read_l(a2) > r;
                }
                _ => {}
            }
            if !self.quick_flag {
                self.vflag = false;
                self.set_flags();
            }
        }
    }

    fn do_sub(&mut self, suba: bool) {
        let (a1, a2) = (self.arg1, self.arg2);
        if suba {
            let sub = match self.opsize {
                0 => self.rb(a2) as i8 as i32 as u32,
                1 => self.read_w(a2) as i16 as i32 as u32,
                2 => self.read_l(a2),
                _ => return,
            };
            let v = self.read_l(a1).wrapping_sub(sub);
            self.write_l(a1, v);
        } else {
            self.cflag = false;
            match self.opsize {
                0 => {
                    let (x, y) = (self.rb(a1), self.rb(a2));
                    self.cflag = y > x;
                    self.wb(a1, x.wrapping_sub(y));
                }
                1 => {
                    let (x, y) = (self.read_w(a1), self.read_w(a2));
                    self.cflag = y > x;
                    self.write_w(a1, x.wrapping_sub(y));
                }
                2 => {
                    let (x, y) = (self.read_l(a1), self.read_l(a2));
                    self.cflag = y > x;
                    self.write_l(a1, x.wrapping_sub(y));
                }
                _ => {}
            }
            if !self.quick_flag {
                self.vflag = false;
                self.set_flags();
            }
        }
    }

    fn logic(&mut self, op: fn(u32, u32) -> u32) {
        let (a1, a2) = (self.arg1, self.arg2);
        match self.opsize {
            0 => {
                let v = op(self.rb(a1) as u32, self.rb(a2) as u32);
                self.wb(a1, v as u8);
            }
            1 => {
                let v = op(self.read_w(a1) as u32, self.read_w(a2) as u32);
                self.write_w(a1, v as u16);
            }
            2 => {
                let v = op(self.read_l(a1), self.read_l(a2));
                self.write_l(a1, v);
            }
            _ => {}
        }
        self.cflag = false;
        self.vflag = false;
        self.set_flags();
    }

    fn do_eor(&mut self) {
        self.logic(|a, b| a ^ b)
    }

    fn do_and(&mut self) {
        self.logic(|a, b| a & b)
    }

    fn do_or(&mut self) {
        self.logic(|a, b| a | b)
    }

    fn do_cmp(&mut self) {
        let saved = self.arg1;
        self.tmp[0] = self.rb(saved);
        if self.opsize != 0 {
            self.tmp[1] = self.rb(saved.add(1));
        }
        if self.opsize == 2 {
            self.tmp[2] = self.rb(saved.add(2));
            self.tmp[3] = self.rb(saved.add(3));
        }
        self.arg1 = Loc::Tmp(0);
        self.quick_flag = false;
        self.do_sub(false);
        self.arg1 = saved;
    }

    fn do_move(&mut self) {
        let (a1, a2) = (self.arg1, self.arg2);
        match self.opsize {
            0 => {
                let v = self.rb(a2);
                self.wb(a1, v)
            }
            1 => {
                let v = self.read_w(a2);
                self.write_w(a1, v)
            }
            2 => {
                let v = self.read_l(a2);
                self.write_l(a1, v)
            }
            _ => {}
        }
        if self.admode != 1 {
            self.cflag = false;
            self.vflag = false;
            self.set_flags();
        }
    }

    fn do_btst(&mut self, a: u8) -> u8 {
        let mut a = a & if self.admode != 0 { 0x7 } else { 0x1f };
        while self.admode == 0 && a >= 8 {
            a -= 8;
            self.arg1 = self.arg1.add(-1);
        }
        self.zflag = self.rb(self.arg1) & (1 << a) == 0;
        a
    }

    fn do_bop(&mut self, b: u8, a: u8) {
        let b = b & 0xc0;
        let a = self.do_btst(a);
        let v = self.rb(self.arg1);
        match b {
            0x40 => self.wb(self.arg1, v ^ (1 << a)),
            0x80 => self.wb(self.arg1, v & !(1 << a)),
            0xc0 => self.wb(self.arg1, v | (1 << a)),
            _ => {}
        }
    }

    fn check_btst(&mut self) {
        self.set_info(self.byte2 & 0x3f);
        self.set_arg1();
        self.set_arg2(true, self.byte1);
        let bit = self.rb(self.arg2);
        self.do_bop(self.byte2, bit);
    }

    fn check_lea(&mut self) {
        if self.byte2 & 0xc0 == 0xc0 {
            self.set_info(self.byte2);
            self.opsize = 2;
            self.set_arg1();
            self.set_arg2(false, self.byte1);
            self.write_w(self.arg2, 0);
            if self.is_reversible {
                self.write_l(self.arg2, self.arg1i);
            } else {
                self.fatal("illegal addressing mode for LEA");
            }
        } else {
            self.fatal("unimplemented instruction CHK");
        }
    }

    fn check_movem(&mut self) {
        self.set_info(self.byte2.wrapping_sub(0x40));
        self.read_word();
        for l in 0..8 {
            if self.byte2 & (1 << l) != 0 {
                self.set_arg1();
                let r = 15 - l;
                self.movem_store(r);
            }
        }
        for l in 0..8 {
            if self.byte1 & (1 << l) != 0 {
                self.set_arg1();
                let r = 7 - l;
                self.movem_store(r);
            }
        }
    }

    fn movem_store(&mut self, r: usize) {
        match self.opsize {
            2 => {
                let v = self.read_reg(r, 2);
                self.write_l(self.arg1, v)
            }
            1 => {
                let v = self.read_reg(r, 1) as u16;
                self.write_w(self.arg1, v)
            }
            _ => {}
        }
    }

    fn check_movem2(&mut self) {
        self.set_info(self.byte2.wrapping_sub(0x40));
        self.read_word();
        for l in 0..8 {
            if self.byte2 & (1 << l) != 0 {
                self.set_arg1();
                self.movem_load(l);
            }
        }
        for l in 0..8 {
            if self.byte1 & (1 << l) != 0 {
                self.set_arg1();
                self.movem_load(8 + l);
            }
        }
    }

    fn movem_load(&mut self, r: usize) {
        match self.opsize {
            2 => {
                let v = self.read_l(self.arg1);
                self.write_reg(r, 2, v)
            }
            1 => {
                let v = self.read_w(self.arg1) as u32;
                self.write_reg(r, 1, v)
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------------
    // Story helpers called through A-line traps
    // ---------------------------------------------------------------

    fn dict_at(&self, a: u16) -> u8 {
        self.story.dict.get(a as usize).copied().unwrap_or(0)
    }

    fn m8(&mut self, a: u16) -> u8 {
        self.rmem(a as u32)
    }

    /// The parser's dictionary lookup (A0FF). A literal port of
    /// Magnetic's `dict_lookup`, itself a port of 6510 code.
    fn dict_lookup(&mut self) {
        let dtab = self.read_reg(8 + 5, 1) as u16;
        let mut output = self.read_reg(8 + 2, 1) as u16;
        let a6 = self.read_reg(8 + 6, 1);
        self.write_reg(8 + 5, 1, a6);
        let mut doff = self.read_reg(8 + 3, 1) as u16;
        let mut adjlist = self.read_reg(8, 1) as u16;
        self.adjectives = Some(adjlist);

        let mut bank = self.read_reg(6, 0) as u16;
        let mut flag: u8 = 0;
        let mut word: u16 = 0;
        let mut matchlen: u8 = 0;
        let mut longest: u8 = 0;
        let mut restart = false;
        let mut accept = false;
        self.write_reg(0, 1, 0);

        loop {
            let mut c = self.dict_at(doff);
            if c == 0x81 || self.fault.is_some() {
                break;
            }
            if c >= 0x80 {
                if c == 0x82 {
                    flag = 0;
                    matchlen = 0;
                    word = 0;
                    let a5 = self.read_reg(8 + 5, 1);
                    self.write_reg(8 + 6, 1, a5);
                    bank = bank.wrapping_add(1);
                    doff = doff.wrapping_add(1);
                    continue;
                }
                let c3 = c;
                c &= 0x5f;
                let a6 = self.read_reg(8 + 6, 1) as u16;
                let c2 = self.m8(a6) & 0x5f;
                if c2 == c {
                    self.write_reg(8 + 6, 1, a6.wrapping_add(1) as u32);
                    let c = self.m8(a6.wrapping_add(1));
                    if c == 0 || c == 0x20 || c == 0x27 {
                        if c == 0x27 {
                            self.write_reg(8 + 6, 1, a6.wrapping_add(2) as u32);
                            let n = self.m8(a6.wrapping_add(2)) as u32;
                            self.write_reg(0, 1, 0x200 + n);
                        }
                        if c3 != 0xa0 {
                            accept = true;
                        }
                    } else {
                        restart = true;
                    }
                } else {
                    restart = true;
                }
            } else {
                c &= 0x5f;
                let a6 = self.read_reg(8 + 6, 1) as u16;
                let c2 = self.m8(a6) & 0x5f;
                if (c2 == c && c != 0) || (c2 == 0 && c == 0x5f) {
                    if c2 == 0 && c == 0x5f {
                        flag = 0x80;
                    }
                    matchlen = matchlen.wrapping_add(1);
                    self.write_reg(8 + 6, 1, a6.wrapping_add(1) as u32);
                    doff = doff.wrapping_add(1);
                } else {
                    restart = true;
                }
            }
            if accept {
                let a2 = self.read_reg(8 + 2, 1) as u16;
                self.wmem(a2 as u32, flag);
                self.wmem(a2.wrapping_add(1) as u32, bank as u8);
                self.write_w(Loc::Mem(a2.wrapping_add(2) as u32), word);
                self.write_reg(8 + 2, 1, a2.wrapping_add(4) as u32);
                if matchlen >= longest {
                    longest = matchlen;
                }
                restart = true;
                accept = false;
            }
            if restart {
                let a5 = self.read_reg(8 + 5, 1);
                self.write_reg(8 + 6, 1, a5);
                flag = 0;
                matchlen = 0;
                word = word.wrapping_add(1);
                loop {
                    let b = self.dict_at(doff);
                    doff = doff.wrapping_add(1);
                    if b >= 0x80 {
                        break;
                    }
                }
                restart = false;
            }
        }
        let a2 = self.read_reg(8 + 2, 1);
        self.write_w(Loc::Mem(a2 & 0xffff), 0xffff);

        // Synonyms.
        let output_bak = output;
        loop {
            let c = self.m8(output.wrapping_add(1));
            if c == 0xff || self.fault.is_some() {
                break;
            }
            if c == 0x0b {
                let w = self.mw(output.wrapping_add(2) as u32);
                let at = dtab.wrapping_add(w.wrapping_mul(2));
                let tmp = u16::from_be_bytes([self.dict_at(at), self.dict_at(at.wrapping_add(1))]);
                self.wmem(output.wrapping_add(1) as u32, (tmp & 0x1f) as u8);
                self.write_w(Loc::Mem(output.wrapping_add(2) as u32), tmp >> 5);
            }
            output = output.wrapping_add(4);
        }
        output = output_bak;

        // Adjectives.
        self.write_reg(1, 1, 0);
        let mut flag2: u8 = 0;
        let output_bak = output;
        let mut output2 = output;
        loop {
            let bank = self.m8(output2.wrapping_add(1));
            if bank == 0xff || self.fault.is_some() {
                break;
            }
            let mut obj_adj = self.read_reg(8 + 1, 1) as u16;
            self.write_reg(1, 0, 0);
            let flag = self.m8(output2);
            let word = self.mw(output2.wrapping_add(2) as u32);
            output2 = output2.wrapping_add(4);
            if self.mw(obj_adj as u32) != 0 && bank == 6 {
                let mut i = word;
                if i != 0 {
                    loop {
                        loop {
                            let b = self.m8(adjlist);
                            adjlist = adjlist.wrapping_add(1);
                            if b == 0 {
                                break;
                            }
                        }
                        i -= 1;
                        if i == 0 {
                            break;
                        }
                    }
                }
                let adjlist_bak = adjlist;
                loop {
                    adjlist = adjlist_bak;
                    let c2 = self.m8(obj_adj.wrapping_add(1));
                    let tmp16 = self.mw(obj_adj as u32);
                    if tmp16 != 0 {
                        obj_adj = obj_adj.wrapping_add(2);
                        let mut c;
                        loop {
                            c = self.m8(adjlist);
                            adjlist = adjlist.wrapping_add(1);
                            // C int promotion: c - 3 can be negative.
                            if c == 0 || c as i32 - 3 == c2 as i32 || self.fault.is_some() {
                                break;
                            }
                        }
                        if c as i32 - 3 != c2 as i32 {
                            self.write_reg(1, 0, 1);
                        }
                    }
                    if !(tmp16 != 0 && self.read_reg(1, 0) == 0) || self.fault.is_some() {
                        break;
                    }
                }
                adjlist = self.read_reg(8, 1) as u16;
            }
            if self.read_reg(1, 0) == 0 {
                flag2 |= flag;
                self.wmem(output as u32, flag2);
                self.wmem(output.wrapping_add(1) as u32, bank);
                self.write_w(Loc::Mem(output.wrapping_add(2) as u32), word);
                output = output.wrapping_add(4);
            }
        }
        self.write_reg(8 + 2, 1, output as u32);
        output = output_bak;

        if flag2 & 0x80 != 0 {
            let tmp16 = output;
            output = output.wrapping_sub(4);
            loop {
                output = output.wrapping_add(4);
                let c = self.m8(output);
                if c & 0x80 != 0 || self.fault.is_some() {
                    break;
                }
            }
            let v = self.read_l(Loc::Mem(output as u32)) & 0x7fff_ffff;
            self.write_l(Loc::Mem(tmp16 as u32), v);
            self.write_reg(8 + 2, 2, tmp16 as u32 + 4);
            if longest > 1 {
                let a5 = self.read_reg(8 + 5, 1);
                self.write_reg(8 + 5, 1, a5 + longest as u32 - 2);
            }
        }
        let a5 = self.read_reg(8 + 5, 1);
        self.write_reg(8 + 6, 1, a5 + 1);
    }

    /// A0 = address of the properties of object D0 (A0FE).
    fn do_findprop(&mut self) {
        let d0 = self.read_reg(0, 1) as u16;
        let mut tmp;
        if (d0 & 0x3fff) > self.fp_size {
            tmp = ((self.fp_size.wrapping_sub(d0 & 0x3fff)) ^ 0xffff) << 1;
            tmp = tmp.wrapping_add(self.fp_tab);
            tmp = self.mw(tmp as u32);
        } else {
            self.write_reg(0, 1, (d0 & 0x7fff) as u32);
            tmp = d0 & 0x7fff;
        }
        tmp &= 0x3fff;
        let a0 = tmp as u32 * 14 + self.properties as u32;
        self.write_reg(8, 2, a0);
    }

    /// The C-string at `addr` in memory.
    fn c_string(&mut self, addr: u32) -> String {
        let mut s = String::new();
        let mut a = addr;
        loop {
            let b = self.rmem(a);
            if b == 0 || self.fault.is_some() || s.len() > 255 {
                break;
            }
            s.push(b as char);
            a = a.wrapping_add(1);
        }
        s
    }

    fn do_line_a(&mut self) {
        let b2 = self.byte2;
        if b2 < 0xdd {
            // Read one key into D1.
            let Some(c) = self.getchar() else {
                self.pc = self.pc.wrapping_sub(2);
                self.status = Some(Status::NeedLine);
                return;
            };
            self.rand();
            if c != 0 {
                self.write_reg(1, 2, c as u32);
            } else if self.do_undo() {
                self.put_str(UNDO_OK);
            } else {
                self.put_str(UNDO_FAIL);
                self.write_reg(1, 2, b'\n' as u32);
            }
            return;
        }
        match b2 - 0xdd {
            0 => {}
            1 => self.write_reg(1, 0, 1), // A0DE: pass the manual check
            2 => {
                // A0DF: Magnetic Windows commands; A1 points at a record.
                // Record: u16 LE length, then `length` bytes: type, data.
                let a1 = self.read_reg(9, 2);
                let len = self.mw(a1).swap_bytes() as u32;
                let dtype = self.rmem(a1.wrapping_add(2));
                let arg = a1.wrapping_add(3);
                let data: Vec<u8> = (0..len.saturating_sub(1).min(256))
                    .map(|i| self.rmem(arg.wrapping_add(i)))
                    .collect();
                match dtype {
                    1 | 3 => {
                        // room, count, count × (direction, room), 0xff
                        let room = data.first().copied().unwrap_or(0);
                        let n = data.get(1).copied().unwrap_or(0) as usize;
                        let exits = data
                            .get(2..)
                            .unwrap_or(&[])
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .take(n)
                            .map(|p| Exit {
                                direction: Direction::from_code(p[0]),
                                room: p[1],
                            })
                            .collect();
                        self.event(if dtype == 3 {
                            Event::Location { room, exits }
                        } else {
                            Event::ExitsChanged { room, exits }
                        });
                    }
                    7 => {
                        let name = self.c_string(arg);
                        self.event(Event::Picture(name));
                    }
                    10 => {
                        let w = match self.rmem(arg) {
                            0 => Window::CarriedItems,
                            1 => Window::RoomItems,
                            2 => Window::Map,
                            3 => Window::Compass,
                            4 => Window::Hints,
                            n => Window::Other(n),
                        };
                        self.event(Event::OpenWindow(w));
                    }
                    13 => {
                        if self.rmem(arg) == 0 {
                            self.event(Event::MusicStop);
                        } else {
                            let name = self.c_string(arg);
                            self.event(Event::Music(name));
                        }
                    }
                    kind => self.event(Event::Unknown { kind, data }),
                }
            }
            3 => {}
            4 => {
                // A0E1: read a line to (A1); A1 ends at its last character,
                // D1.W = 0 if fine.
                if self.input.is_empty() && !self.undo_requested {
                    self.pc = self.pc.wrapping_sub(2);
                    self.status = Some(Status::NeedLine);
                    return;
                }
                self.rand();
                let start = self.read_reg(9, 2);
                let mut n: u32 = 0;
                loop {
                    let c = self.getchar().unwrap_or(b'\n');
                    if c == 0 {
                        if self.do_undo() {
                            self.put_str(UNDO_OK);
                            self.putchar(b'\n');
                            return;
                        }
                        self.put_str(UNDO_FAIL);
                        n = 0;
                        self.wmem(start, b'\n');
                        n += 1;
                        self.put_str("\n>");
                        break;
                    }
                    self.wmem(start.wrapping_add(n), c);
                    n += 1;
                    if c == b'\n' || n >= 256 {
                        break;
                    }
                }
                self.input.clear();
                self.write_reg(9, 2, start.wrapping_add(n).wrapping_sub(1));
                self.write_reg(1, 1, if n != 256 && n != 1 { 0 } else { 1 });
            }
            5 => {}
            6 => {
                if self.read_reg(1, 2) == 0 && self.read_reg(6, 2) == 0 {
                    self.event(Event::PictureOff);
                }
            }
            7 => {
                let sp = self.read_reg(15, 2).wrapping_add(4);
                self.write_reg(15, 2, sp);
                self.pc = self.pop();
            }
            8 | 9 => {
                self.pc = self.pop();
                self.zflag = b2 == 0xe5;
            }
            10 => self.zflag = true,
            11 => self.zflag = false,
            12 => {
                // A0E9: copy a dictionary word to (A0)
                let mut ptr = self.read_reg(8, 1) as u16;
                let mut ptr2 = self.read_reg(9, 1) as u16;
                loop {
                    let c = self.dict_at(ptr2);
                    ptr2 = ptr2.wrapping_add(1);
                    self.wmem(ptr as u32, c);
                    ptr = ptr.wrapping_add(1);
                    if c & 0x80 != 0 || self.fault.is_some() {
                        break;
                    }
                }
                self.write_reg(8, 1, ptr as u32);
                self.write_reg(9, 1, ptr2 as u32);
            }
            13 => {
                // A0EA: print the dictionary word at A1 in output mode D1
                let mut ptr = self.read_reg(9, 1) as u16;
                let saved = self.read_reg(3, 0);
                let d1 = self.read_reg(1, 0);
                self.write_reg(3, 0, d1);
                loop {
                    let c = self.dict_at(ptr);
                    ptr = ptr.wrapping_add(1);
                    self.char_out(c);
                    if c >= 0x80 {
                        break;
                    }
                }
                self.write_reg(9, 1, ptr as u32);
                self.write_reg(3, 0, saved);
            }
            14 => {
                let at = self.read_reg(9, 1) as usize;
                let v = self.read_reg(1, 0) as u8;
                if let Some(b) = std::sync::Arc::make_mut(&mut self.story).dict.get_mut(at) {
                    *b = v;
                }
            }
            15 => {
                let v = self.dict_at(self.read_reg(9, 1) as u16);
                self.write_reg(1, 0, v as u32);
            }
            16 => self.running = false,
            17 => self.restart_game(),
            18 => {} // printer
            19 => {
                // A0F0: Do_picture(D0) – not used by Magnetic Windows games.
            }
            20 => {
                // A1 = nth_string(A1, D0)
                let mut ptr = self.read_reg(9, 1) as u16;
                let mut n = self.read_reg(0, 1);
                while n > 0 {
                    loop {
                        let b = self.m8(ptr);
                        ptr = ptr.wrapping_add(1);
                        if b == 0 || self.fault.is_some() {
                            break;
                        }
                    }
                    n -= 1;
                }
                self.write_reg(9, 1, ptr as u32);
            }
            21 => {
                self.cflag = false;
                let d2 = self.read_reg(2, 1);
                self.write_reg(0, 1, d2);
                self.do_findprop();
                let mut ptr = self.read_reg(8, 1) as u16;
                while self.read_reg(2, 1) > 0 && self.fault.is_none() {
                    if self.mw(ptr.wrapping_add(12) as u32) & 0x3fff != 0 {
                        self.cflag = true;
                        break;
                    }
                    if self.read_reg(2, 1) == (self.read_reg(4, 1) & 0x7fff) {
                        self.cflag = true;
                        break;
                    }
                    ptr = ptr.wrapping_sub(0x0e);
                    let d2 = self.read_reg(2, 1) - 1;
                    self.write_reg(2, 1, d2);
                }
            }
            22 => {
                let c = self.read_reg(1, 0) as u8;
                self.char_out(c);
            }
            23 => {
                // A0F4: save D1.W bytes from A1; D7 = 0 if it worked.
                let a1 = self.read_reg(9, 2) as usize;
                let n = self.read_reg(1, 1) as usize;
                match self.mem.get(a1..a1 + n) {
                    Some(bytes) => {
                        let bytes = bytes.to_vec();
                        self.pending = Pending::Save;
                        self.status = Some(Status::Save(bytes));
                    }
                    None => self.write_reg(7, 0, 1),
                }
            }
            24 => {
                // A0F5: load D1.W bytes to A1; D7 = 0 if it worked.
                let a1 = self.read_reg(9, 2);
                let n = self.read_reg(1, 1) as usize;
                self.pending = Pending::Load { addr: a1, size: n };
                self.status = Some(Status::Load(n));
            }
            25 => {
                let l = self.read_reg(1, 0);
                let r = self.rand() % if l != 0 { l } else { 1 };
                self.write_reg(1, 1, r);
            }
            26 => {
                let t = self.rand() as u16;
                self.write_reg(0, 0, t.wrapping_add(t >> 8) as u32);
            }
            27 => self.write_string(),
            28 => self.get_inventory_item(),
            29 => {
                let mut ptr = self.read_reg(8, 1) as u16;
                loop {
                    let hit = if self.read_reg(5, 0) != 0 {
                        (self.mw(ptr as u32) & 0x3fff) as u32 == self.read_reg(2, 1)
                    } else {
                        self.m8(ptr) as u32 == self.read_reg(2, 0)
                    };
                    if self.read_reg(3, 1) == self.read_reg(4, 1) {
                        self.cflag = false;
                        self.write_reg(8, 1, ptr as u32);
                    } else {
                        let d3 = self.read_reg(3, 1) + 1;
                        self.write_reg(3, 1, d3);
                        ptr = ptr.wrapping_add(0x0e);
                        if hit {
                            self.cflag = true;
                            self.write_reg(8, 1, ptr as u32);
                        }
                    }
                    if hit || self.read_reg(3, 1) == self.read_reg(4, 1) || self.fault.is_some() {
                        break;
                    }
                }
            }
            30 => {
                let mut ptr = self.read_reg(9, 1) as u16;
                loop {
                    loop {
                        let b = self.dict_at(ptr);
                        ptr = ptr.wrapping_add(1);
                        if b >= 0x80 {
                            break;
                        }
                    }
                    let d2 = self.read_reg(2, 1).wrapping_sub(1) & 0xffff;
                    self.write_reg(2, 1, d2);
                    if d2 == 0 {
                        break;
                    }
                }
                self.write_reg(9, 1, ptr as u32);
            }
            31 => {
                let mut ptr = self.read_reg(8, 1) as u16;
                let mut ptr2 = self.read_reg(9, 1) as u16;
                loop {
                    loop {
                        let b = self.dict_at(ptr);
                        ptr = ptr.wrapping_add(1);
                        if b >= 0x80 {
                            break;
                        }
                    }
                    loop {
                        let b = self.m8(ptr2);
                        ptr2 = ptr2.wrapping_add(1);
                        if b == 0 || self.fault.is_some() {
                            break;
                        }
                    }
                    let d0 = self.read_reg(0, 1).wrapping_sub(1) & 0xffff;
                    self.write_reg(0, 1, d0);
                    if d0 == 0 {
                        break;
                    }
                }
                self.write_reg(8, 1, ptr as u32);
                self.write_reg(9, 1, ptr2 as u32);
            }
            32 => {
                self.properties = self.read_reg(8, 1) as u16;
                self.fl_sub = self.read_reg(8 + 3, 1) as u16;
                self.fl_tab = self.read_reg(8 + 5, 1) as u16;
                self.fl_size = (self.read_reg(7, 1) as u16).wrapping_add(1);
                self.fp_tab = self.read_reg(8 + 6, 1) as u16;
                self.fp_size = self.read_reg(6, 1) as u16;
            }
            33 => self.do_findprop(),
            34 => self.dict_lookup(),
            _ => {}
        }
    }

    /// A0F9: Z, D0 = next item carried by the player, searching down from D0.
    fn get_inventory_item(&mut self) {
        self.zflag = false;
        let mut ptr = self.read_reg(0, 1) as u16;
        loop {
            self.write_reg(0, 1, ptr as u32);
            loop {
                self.do_findprop();
                let p = self.read_reg(8, 1) as u16;
                if self.m8(p.wrapping_add(5)) & 1 != 0 {
                    break;
                }
                let l1c = self.m8(p.wrapping_add(6));
                let parent = self.mw(p.wrapping_add(8) as u32);
                if l1c == 0 {
                    if parent == 0 {
                        self.zflag = true;
                    }
                    break;
                }
                if l1c & 0xcc != 0 {
                    break;
                }
                if parent == 0 {
                    self.zflag = true;
                    break;
                }
                self.write_reg(0, 1, parent as u32);
                if self.fault.is_some() {
                    return;
                }
            }
            ptr = ptr.wrapping_sub(1);
            if self.zflag || ptr == 0 {
                break;
            }
        }
        self.write_reg(0, 1, ptr.wrapping_add(1) as u32);
    }

    fn restart_game(&mut self) {
        let n = self.story.undo_size;
        let r = self.restart.clone();
        self.mem[..n].copy_from_slice(&r);
        self.undo_stat = [false, false];
        self.reset_cpu();
        self.event(Event::Restarted);
    }

    // ---------------------------------------------------------------
    // The instruction decoder
    // ---------------------------------------------------------------

    fn step(&mut self) {
        if self.pc == self.story.undo_pc {
            self.save_undo();
        }
        self.icount += 1;
        self.read_word();
        let (b1, b2) = (self.byte1, self.byte2);
        match b1 >> 1 {
            0x00 => {
                if b1 == 0x00 {
                    if b2 == 0x3c || b2 == 0x7c {
                        self.read_word();
                        let b = self.byte2;
                        if b & 1 != 0 {
                            self.cflag = true
                        }
                        if b & 2 != 0 {
                            self.vflag = true
                        }
                        if b & 4 != 0 {
                            self.zflag = true
                        }
                        if b & 8 != 0 {
                            self.nflag = true
                        }
                    } else {
                        self.get_arg();
                        self.do_or();
                    }
                } else {
                    self.check_btst();
                }
            }
            0x01 => {
                if b1 == 0x02 {
                    if b2 == 0x3c || b2 == 0x7c {
                        self.read_word();
                        let b = self.byte2;
                        if b & 1 == 0 {
                            self.cflag = false
                        }
                        if b & 2 == 0 {
                            self.vflag = false
                        }
                        if b & 4 == 0 {
                            self.zflag = false
                        }
                        if b & 8 == 0 {
                            self.nflag = false
                        }
                    } else {
                        self.get_arg();
                        self.do_and();
                    }
                } else {
                    self.check_btst();
                }
            }
            0x02 => {
                if b1 == 0x04 {
                    self.get_arg();
                    self.do_sub(false);
                } else {
                    self.check_btst();
                }
            }
            0x03 => {
                if b1 == 0x06 {
                    self.get_arg();
                    self.do_add(false);
                } else {
                    self.check_btst();
                }
            }
            0x04 => {
                if b1 == 0x08 {
                    self.set_info(b2 & 0x3f);
                    let l1c = self.rmem(self.pc.wrapping_add(1));
                    self.pc = self.pc.wrapping_add(2);
                    self.set_arg1();
                    self.do_bop(b2, l1c);
                } else {
                    self.check_btst();
                }
            }
            0x05 => {
                if b1 == 0x0a {
                    if b2 == 0x3c || b2 == 0x7c {
                        self.read_word();
                        let b = self.byte2;
                        if b & 1 != 0 {
                            self.cflag = !self.cflag
                        }
                        if b & 2 != 0 {
                            self.vflag = !self.vflag
                        }
                        if b & 4 != 0 {
                            self.zflag = !self.zflag
                        }
                        if b & 8 != 0 {
                            self.nflag = !self.nflag
                        }
                    } else {
                        self.get_arg();
                        self.do_eor();
                    }
                } else {
                    self.check_btst();
                }
            }
            0x06 => {
                if b1 == 0x0c {
                    self.get_arg();
                    self.do_cmp();
                } else {
                    self.check_btst();
                }
            }
            0x07 => self.check_btst(),

            0x08..=0x0f => self.op_move(0x00),
            0x10..=0x17 => self.op_move(0x80),
            0x18..=0x1f => self.op_move(0x40),

            0x20 => {
                if b1 == 0x40 {
                    self.fatal("unimplemented instructions NEGX and MOVE SR,xx");
                } else {
                    self.check_lea();
                }
            }
            0x21 => {
                if b1 == 0x42 {
                    if b2 & 0xc0 == 0xc0 {
                        self.fatal("unimplemented instruction MOVE CCR,xx");
                    } else {
                        self.set_info(b2);
                        self.set_arg1();
                        match self.opsize {
                            0 => self.wb(self.arg1, 0),
                            1 => self.write_w(self.arg1, 0),
                            2 => self.write_l(self.arg1, 0),
                            _ => {}
                        }
                        self.nflag = false;
                        self.cflag = false;
                        self.zflag = true;
                    }
                } else {
                    self.check_lea();
                }
            }
            0x22 => {
                if b1 == 0x44 {
                    if b2 & 0xc0 == 0xc0 {
                        // MOVE to CCR
                        self.zflag = false;
                        self.nflag = false;
                        self.cflag = false;
                        self.vflag = false;
                        self.set_info(b2 & 0x7f);
                        self.set_arg1();
                        let b = self.rb(self.arg1.add(1));
                        self.byte2 = b;
                        self.cflag = b & 1 != 0;
                        self.vflag = b & 2 != 0;
                        self.zflag = b & 4 != 0;
                        self.nflag = b & 8 != 0;
                    } else {
                        // NEG
                        self.set_info(b2);
                        self.set_arg1();
                        self.cflag = true;
                        match self.opsize {
                            0 => {
                                let v = self.rb(self.arg1).wrapping_neg();
                                self.wb(self.arg1, v);
                                self.cflag = v != 0;
                            }
                            1 => {
                                let v = self.read_w(self.arg1).wrapping_neg();
                                self.write_w(self.arg1, v);
                                self.cflag = v != 0;
                            }
                            2 => {
                                let v = self.read_l(self.arg1).wrapping_neg();
                                self.write_l(self.arg1, v);
                                self.cflag = v != 0;
                            }
                            _ => {}
                        }
                        self.vflag = false;
                        self.set_flags();
                    }
                } else {
                    self.check_lea();
                }
            }
            0x23 => {
                if b1 == 0x46 {
                    if b2 & 0xc0 == 0xc0 {
                        self.fatal("unimplemented instruction MOVE xx,SR");
                    } else {
                        // NOT
                        self.set_info(b2);
                        self.set_arg1();
                        self.tmp = [0xff; 4];
                        self.arg2 = Loc::Tmp(0);
                        self.do_eor();
                    }
                } else {
                    self.check_lea();
                }
            }
            0x24 => {
                if b1 == 0x48 {
                    if b2 & 0xf8 == 0x40 {
                        // SWAP
                        self.opsize = 2;
                        self.admode = 0;
                        self.regnr = b2 & 7;
                        self.set_arg1();
                        let hi = self.read_w(self.arg1);
                        let lo = self.read_w(self.arg1.add(2));
                        self.write_w(self.arg1, lo);
                        self.write_w(self.arg1.add(2), hi);
                        self.set_flags();
                    } else if b2 & 0xf8 == 0x80 {
                        // EXT.W
                        self.opsize = 1;
                        self.admode = 0;
                        self.regnr = b2 & 7;
                        self.set_arg1();
                        let v = if self.rb(self.arg1.add(1)) > 0x7f {
                            0xff
                        } else {
                            0
                        };
                        self.wb(self.arg1, v);
                        self.set_flags();
                    } else if b2 & 0xf8 == 0xc0 {
                        // EXT.L
                        self.opsize = 2;
                        self.admode = 0;
                        self.regnr = b2 & 7;
                        self.set_arg1();
                        let v = if self.read_w(self.arg1.add(2)) > 0x7fff {
                            0xffff
                        } else {
                            0
                        };
                        self.write_w(self.arg1, v);
                        self.set_flags();
                    } else if b2 & 0xc0 == 0x40 {
                        // PEA
                        self.set_info((b2 & 0x3f) | 0x80);
                        self.set_arg1();
                        if self.is_reversible {
                            self.push(self.arg1i);
                        } else {
                            self.fatal("illegal addressing mode for PEA");
                        }
                    } else {
                        self.check_movem();
                    }
                } else {
                    self.check_lea();
                }
            }
            0x25 => {
                if b1 == 0x4a {
                    if b2 & 0xc0 == 0xc0 {
                        self.fatal("unimplemented instruction TAS");
                    } else {
                        self.set_info(b2);
                        self.set_arg1();
                        self.cflag = false;
                        self.vflag = false;
                        self.set_flags();
                    }
                } else {
                    self.check_lea();
                }
            }
            0x26 => {
                if b1 == 0x4c {
                    self.check_movem2();
                } else {
                    self.check_lea();
                }
            }
            0x27 => {
                if b1 == 0x4e {
                    if b2 == 0x75 {
                        self.pc = self.pop();
                    } else if b2 == 0x71 {
                        // NOP
                    } else if b2 & 0xc0 == 0xc0 {
                        self.set_info(b2 | 0xc0);
                        self.set_arg1();
                        if self.is_reversible {
                            self.pc = self.arg1i;
                        } else {
                            self.fatal("illegal addressing mode for JMP");
                        }
                    } else if b2 & 0xc0 == 0x80 {
                        self.set_info(b2 | 0xc0);
                        self.set_arg1();
                        self.push(self.pc);
                        if self.is_reversible {
                            self.pc = self.arg1i;
                        } else {
                            self.fatal("illegal addressing mode for JSR");
                        }
                    } else {
                        self.fatal("unimplemented instructions 0x4EXX");
                    }
                } else {
                    self.check_lea();
                }
            }

            0x28..=0x2f => {
                if b2 & 0xc0 == 0xc0 {
                    self.set_info(b2 & 0x3f);
                    self.set_arg1();
                    if self.admode == 1 {
                        // DBcc: the counter is the low word of Dn.
                        if !self.condition(b1) {
                            let Loc::Reg(o) = self.arg1 else {
                                unreachable!()
                            };
                            let counter = Loc::Reg(o - 32 - 1);
                            let v = self.read_w(counter).wrapping_sub(1);
                            self.write_w(counter, v);
                            if v != 0xffff {
                                self.branch(0);
                            } else {
                                self.pc = self.pc.wrapping_add(2);
                            }
                        } else {
                            self.pc = self.pc.wrapping_add(2);
                        }
                    } else {
                        // Scc
                        let v = if self.condition(b1) { 0xff } else { 0 };
                        self.wb(self.arg1, v);
                    }
                } else {
                    // ADDQ / SUBQ
                    self.set_info(b2);
                    self.set_arg1();
                    self.quick_flag = self.admode == 1;
                    let n = (b1 >> 1) & 7;
                    self.tmp = [0, 0, 0, if n != 0 { n } else { 8 }];
                    self.arg2 = align(Loc::Tmp(0), self.opsize);
                    if b1 & 1 == 1 {
                        self.do_sub(false);
                    } else {
                        self.do_add(false);
                    }
                }
            }

            0x30 => {
                if b1 == 0x61 {
                    let ret = if b2 == 0 { self.pc + 2 } else { self.pc };
                    self.push(ret);
                }
                if b1 == 0x60 && b2 == 0xfe {
                    self.running = false; // infinite loop: the game is over
                }
                self.branch(b2);
            }
            0x31..=0x37 => {
                if !self.condition(b1) {
                    if b2 == 0 {
                        self.pc = self.pc.wrapping_add(2);
                    }
                } else {
                    self.branch(b2);
                }
            }

            0x38..=0x3f => {
                // MOVEQ
                let r = ((b1 >> 1) & 7) as usize * 4;
                let fill = if b2 > 127 { 0xff } else { 0 };
                self.regs[r] = fill;
                self.regs[r + 1] = fill;
                self.regs[r + 2] = fill;
                self.regs[r + 3] = b2;
                self.nflag = fill != 0;
                self.zflag = b2 == 0;
            }

            0x40..=0x47 => {
                if b2 & 0xc0 == 0xc0 {
                    self.fatal("unimplemented instructions DIVS and DIVU");
                } else if b2 & 0xf0 == 0 && b1 & 1 != 0 {
                    self.fatal("unimplemented instruction SBCD");
                } else {
                    self.set_info(b2);
                    self.set_arg1();
                    self.set_arg2(true, b1);
                    if b1 & 1 == 0 {
                        self.swap_args();
                    }
                    self.do_or();
                }
            }

            0x48..=0x4f => {
                self.quick_flag = false;
                if b2 & 0xc0 == 0xc0 {
                    self.set_info(if b1 & 1 == 1 { b2 & 0xbf } else { b2 & 0x7f });
                    self.set_arg1();
                    self.set_arg2_nosize(false, b1);
                    self.swap_args();
                    self.do_sub(true);
                } else {
                    self.set_info(b2);
                    self.set_arg1();
                    self.set_arg2(true, b1);
                    if b1 & 1 == 0 {
                        self.swap_args();
                    }
                    self.do_sub(false);
                }
            }

            0x50 | 0x56 | 0x57 => self.do_line_a(),
            0x51 => self.pc = self.pop(),
            0x52 => {
                let ret = if b2 == 0 { self.pc + 2 } else { self.pc };
                self.push(ret);
                self.branch(b2);
            }
            0x53 => {
                if b2 & 0xc0 == 0xc0 {
                    self.fatal("unimplemented instructions LINE_A #$6C0-#$6FF");
                } else {
                    self.set_info(b2);
                    self.set_arg1();
                    self.cflag = false;
                    self.vflag = false;
                    self.set_flags();
                }
            }
            0x54 => self.check_movem(),
            0x55 => self.check_movem2(),

            0x58..=0x5f => {
                if b2 & 0xc0 == 0xc0 {
                    self.set_info(if b1 & 1 == 1 { b2 & 0xbf } else { b2 & 0x7f });
                    self.set_arg1();
                    self.set_arg2(false, b1);
                    self.swap_args();
                    self.do_cmp();
                } else if b1 & 1 == 0 {
                    self.set_info(b2);
                    self.set_arg1();
                    self.set_arg2(true, b1);
                    self.swap_args();
                    self.do_cmp();
                } else {
                    self.set_info(b2);
                    self.set_arg1();
                    self.set_arg2(true, b1);
                    self.do_eor();
                }
            }

            0x60..=0x67 => {
                if b1 & 1 == 0 {
                    if b2 & 0xc0 == 0xc0 {
                        self.fatal("unimplemented instruction MULU");
                    } else {
                        self.set_info(b2);
                        self.set_arg1();
                        self.set_arg2(true, b1);
                        self.swap_args();
                        self.do_and();
                    }
                } else if b2 & 0xf8 == 0x40 {
                    self.opsize = 2;
                    self.set_arg2(true, b2 << 1);
                    self.swap_args();
                    self.set_arg2(true, b1);
                    self.exchange();
                } else if b2 & 0xf8 == 0x48 {
                    self.opsize = 2;
                    self.set_arg2(false, b2 << 1);
                    self.swap_args();
                    self.set_arg2(false, b1);
                    self.exchange();
                } else if b2 & 0xf8 == 0x88 {
                    self.opsize = 2;
                    self.set_arg2(false, b2 << 1);
                    self.swap_args();
                    self.set_arg2(true, b1);
                    self.exchange();
                } else if b2 & 0xc0 == 0xc0 {
                    self.fatal("unimplemented instruction MULS");
                } else {
                    self.set_info(b2);
                    self.set_arg1();
                    self.set_arg2(true, b1);
                    self.do_and();
                }
            }

            0x68..=0x6f => {
                self.quick_flag = false;
                if b2 & 0xc0 == 0xc0 {
                    self.set_info(if b1 & 1 == 1 { b2 & 0xbf } else { b2 & 0x7f });
                    self.set_arg1();
                    self.set_arg2_nosize(false, b1);
                    self.swap_args();
                    self.do_add(true);
                } else {
                    self.set_info(b2);
                    self.set_arg1();
                    self.set_arg2(true, b1);
                    if b1 & 1 == 0 {
                        self.swap_args();
                    }
                    self.do_add(false);
                }
            }

            0x70..=0x77 => self.op_shift(),

            0x78..=0x7f => {
                // F-line: programmable shortcuts from the link table.
                let ptr = ((b1 as u16 & 7) << 8) | b2 as u16;
                if ptr >= self.fl_size {
                    if b1 & 8 == 0 {
                        self.push(self.pc);
                    }
                    let p = ((b1 as u16) << 8 | b2 as u16 | 0x0800) ^ 0xffff;
                    let p = self.fl_tab.wrapping_add(p.wrapping_mul(2));
                    let d = self.mw(p as u32) as i16;
                    self.pc = (p as u32).wrapping_add(d as i32 as u32);
                } else {
                    self.push(self.pc);
                    self.pc = self.fl_sub as u32;
                }
            }
            _ => self.fatal("Constants aren't and variables don't"),
        }
    }

    fn exchange(&mut self) {
        let a = self.read_l(self.arg1);
        let b = self.read_l(self.arg2);
        self.write_l(self.arg1, b);
        self.write_l(self.arg2, a);
    }

    fn op_move(&mut self, size_bits: u8) {
        let (b1, b2) = (self.byte1, self.byte2);
        self.set_info((b2 & 0x3f) | size_bits);
        self.set_arg1();
        self.swap_args();
        let dest = ((b1 >> 1) & 0x07) | ((b2 >> 3) & 0x18) | ((b1 << 5) & 0x20);
        self.set_info(dest | size_bits);
        self.set_arg1();
        self.do_move();
    }

    fn op_shift(&mut self) {
        let b1 = self.byte1;
        let b2 = self.byte2;
        let (mut count, kind);
        if b2 & 0xc0 == 0xc0 {
            self.set_info(b2 & 0xbf);
            self.set_arg1();
            count = 1u8;
            kind = (b1 >> 1) & 3;
        } else {
            self.set_info(b2 & 0xc7);
            self.set_arg1();
            if b2 & 0x20 == 0 {
                count = (b1 >> 1) & 7;
                if count == 0 {
                    count = 8;
                }
            } else {
                count = self.read_reg(((b1 >> 1) & 7) as usize, 0) as u8;
            }
            kind = (b2 >> 3) & 3;
        }
        let rotate = kind == 3;
        let a = self.arg1;
        let right = b1 & 1 == 0;
        while count > 0 {
            count -= 1;
            match self.opsize {
                0 => {
                    let v = self.rb(a);
                    let (r, c) = if right {
                        let c = v & 1 != 0;
                        (v >> 1 | if c && rotate { 0x80 } else { 0 }, c)
                    } else {
                        let c = v & 0x80 != 0;
                        (v << 1 | if c && rotate { 1 } else { 0 }, c)
                    };
                    self.wb(a, r);
                    self.cflag = c;
                }
                1 => {
                    let v = self.read_w(a);
                    let (r, c) = if right {
                        let c = v & 1 != 0;
                        (v >> 1 | if c && rotate { 0x8000 } else { 0 }, c)
                    } else {
                        let c = v & 0x8000 != 0;
                        (v << 1 | if c && rotate { 1 } else { 0 }, c)
                    };
                    self.write_w(a, r);
                    self.cflag = c;
                }
                2 => {
                    let v = self.read_l(a);
                    let (r, c) = if right {
                        let c = v & 1 != 0;
                        (v >> 1 | if c && rotate { 0x8000_0000 } else { 0 }, c)
                    } else {
                        let c = v & 0x8000_0000 != 0;
                        (v << 1 | if c && rotate { 1 } else { 0 }, c)
                    };
                    self.write_l(a, r);
                    self.cflag = c;
                }
                _ => {}
            }
        }
        self.set_flags();
    }
}
