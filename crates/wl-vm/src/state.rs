//! Reading the game's state out of VM memory, for the item lists.
//!
//! Objects are numbered from 1. Each has a 14-byte property record at
//! `properties + 14 × n` (see the A0FE trap). Fields used here:
//!
//! ```text
//! +5  bit 0: not listed by the inventory routine
//! +6  flags: 0x04 worn, 0x08 body part, 0x40 room, 0x80 hidden
//!            (the inventory routine skips any of 0xcc)
//! +8  u16    parent: the room or object containing it; 0 = the player
//! ```
//!
//! Rooms are objects 1…n with flag 0x40 and themselves as parent.
//! Object n's noun is word n−1 of dictionary bank 6, and its icon (if any)
//! is the archive icon `ic<n>`. Worked out by comparing the records with
//! what the game says; see the notes in the README.

use crate::vm::Vm;

pub const WORN: u8 = 0x04;
pub const BODY_PART: u8 = 0x08;
pub const ROOM: u8 = 0x40;
pub const HIDDEN: u8 = 0x80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Object {
    pub id: u16,
    pub parent: u16,
    pub flags: u8,
    pub unlisted: bool,
}

impl Object {
    pub fn is(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }
}

/// Words of dictionary bank `bank` (banks separated by 0x82, words end in
/// a byte with the top bit set, the dictionary ends with 0x81).
pub fn dictionary_bank(dict: &[u8], bank: usize) -> Vec<String> {
    let mut banks: Vec<Vec<String>> = vec![Vec::new()];
    let mut word = String::new();
    for &c in dict {
        match c {
            0x81 => break,
            0x82 => banks.push(Vec::new()),
            _ => {
                word.push((c & 0x7f) as char);
                if c >= 0x80 {
                    banks
                        .last_mut()
                        .unwrap()
                        .push(std::mem::take(&mut word).trim().to_string());
                }
            }
        }
    }
    banks.into_iter().nth(bank).unwrap_or_default()
}

pub struct World<'a> {
    vm: &'a Vm,
}

impl<'a> World<'a> {
    pub fn new(vm: &'a Vm) -> Self {
        World { vm }
    }

    /// The property record of object `id`, if the table has been set up.
    pub fn object(&self, id: u16) -> Option<Object> {
        let base = self.vm.properties() as usize;
        if base == 0 || id == 0 || id as usize > self.count() {
            return None;
        }
        let rec = self
            .vm
            .memory()
            .get(base + id as usize * 14..base + id as usize * 14 + 14)?;
        Some(Object {
            id,
            parent: u16::from_be_bytes([rec[8], rec[9]]) & 0x3fff,
            flags: rec[6],
            unlisted: rec[5] & 1 != 0,
        })
    }

    /// Number of objects with a plain property record.
    pub fn count(&self) -> usize {
        self.vm.object_table_size() as usize
    }

    pub fn objects(&self) -> impl Iterator<Item = Object> + '_ {
        (1..=self.count() as u16).filter_map(|n| self.object(n))
    }

    /// Whether `obj` is somewhere on the player: carried, or inside
    /// something carried. Mirrors the game's inventory routine (A0F9).
    fn on_player(&self, obj: Object) -> bool {
        let mut o = obj;
        for _ in 0..32 {
            if o.unlisted {
                return false;
            }
            if o.flags == 0 {
                return o.parent == 0;
            }
            if o.flags & 0xcc != 0 {
                return false;
            }
            if o.parent == 0 {
                return true;
            }
            match self.object(o.parent) {
                Some(p) => o = p,
                None => return false,
            }
        }
        false
    }

    /// Items the player carries (directly or in a container).
    pub fn carried(&self) -> Vec<Object> {
        self.objects().filter(|o| self.on_player(*o)).collect()
    }

    /// Items the player wears.
    pub fn worn(&self) -> Vec<Object> {
        self.objects()
            .filter(|o| o.parent == 0 && o.is(WORN) && !o.is(HIDDEN) && !o.is(BODY_PART))
            .collect()
    }

    /// Adjective numbers (word index in dictionary bank 5) of object
    /// `id`, in the story's order. The lists store number + 4.
    pub fn adjectives(&self, id: u16) -> Vec<u8> {
        let (Some(table), Some(word)) = (self.vm.adjective_table(), id.checked_sub(1)) else {
            return Vec::new();
        };
        let mem = self.vm.memory();
        let mut at = table as usize;
        for _ in 0..word {
            while mem.get(at).is_some_and(|&b| b != 0) {
                at += 1;
            }
            at += 1;
        }
        let mut out = Vec::new();
        while let Some(&b) = mem.get(at) {
            if b == 0 || out.len() > 8 {
                break;
            }
            out.push(b.wrapping_sub(4));
            at += 1;
        }
        out
    }

    /// Visible things whose parent is `room`.
    pub fn in_room(&self, room: u16) -> Vec<Object> {
        self.objects()
            .filter(|o| {
                o.parent == room
                    && o.id != room
                    && o.flags & (HIDDEN | ROOM | BODY_PART) == 0
                    && !o.unlisted
            })
            .collect()
    }
}
