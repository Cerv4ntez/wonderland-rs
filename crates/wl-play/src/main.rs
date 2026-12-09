//! wl-play <game-dir>: play in the terminal. Lines starting with `#` are
//! commands for this front end: `#undo`, `#quit`.
//!
//! Saved games go to `wonderland-<n>.sav` in the current folder.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use wl_data::Archive;
use wl_vm::{Event, Input, Status, Story, Vm};

fn main() -> Result<()> {
    let Some(dir) = std::env::args().nth(1).map(PathBuf::from) else {
        bail!("usage: wl-play <game-dir>");
    };
    let archive = Archive::open(&dir).context("opening game data")?;
    let story = Story::from_archive(&archive)?;
    let seed = match std::env::var("WL_SEED") {
        Ok(s) => s.parse().context("WL_SEED must be a number")?,
        Err(_) => SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as u32,
    };
    let mut vm = Vm::new(story, seed);
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    let mut out = std::io::stdout();
    let mut room = 0u16;

    loop {
        let status = vm.run(100_000);
        for e in vm.take_events() {
            if let Event::Location { room: r, .. } = &e {
                room = *r as u16;
            }
            match e {
                Event::Text(t) => print!("{t}"),
                other => print!("\n[{other:?}]\n"),
            }
        }
        out.flush()?;
        match status {
            Status::Running => {}
            Status::NeedLine => {
                let Some(line) = lines.next().transpose()? else {
                    break;
                };
                match line.trim() {
                    "#quit" => break,
                    "#undo" => vm.send(Input::Undo),
                    l if l.starts_with("#dump ") => {
                        // Debugging: write the story's memory to a file.
                        std::fs::write(l[6..].trim(), vm.memory())?;
                        vm.send_line("");
                    }
                    l if l.starts_with("#poke ") => {
                        let v: Vec<usize> = l[6..]
                            .split_whitespace()
                            .filter_map(|x| usize::from_str_radix(x, 16).ok())
                            .collect();
                        if let [addr, value] = v[..] {
                            vm.memory_mut()[addr..addr + 2]
                                .copy_from_slice(&(value as u16).to_be_bytes());
                        }
                        vm.send_line("");
                    }
                    l if l.starts_with("#probe ") => {
                        // Debugging: try commands on a copy of the game.
                        let t0 = std::time::Instant::now();
                        let n = l[7..].split(',').filter_map(|c| vm.probe(c.trim())).count();
                        println!("[{n} probes in {:?}]", t0.elapsed());
                        for cmd in l[7..].split(',') {
                            if let Some((text, ids)) = vm.probe(cmd.trim()) {
                                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                                println!(
                                    "[probe {cmd}: {ids:?} {}]",
                                    text.chars().take(60).collect::<String>()
                                );
                            }
                        }
                        vm.send_line("");
                    }
                    "#objects" => {
                        dump_objects(&vm, room);
                        vm.send_line("");
                    }
                    l => {
                        if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                            println!("{l}");
                        }
                        vm.send_line(l)
                    }
                }
            }
            Status::Save(bytes) => {
                let path = next_free_save();
                let ok = std::fs::write(&path, &bytes).is_ok();
                println!(
                    "[saved {} bytes to {}: {}]",
                    bytes.len(),
                    path.display(),
                    if ok { "ok" } else { "failed" }
                );
                vm.save_done(ok);
            }
            Status::Load(size) => {
                print!("[load which file? ] ");
                out.flush()?;
                let name = lines.next().transpose()?.unwrap_or_default();
                let data = std::fs::read(name.trim()).ok();
                vm.load_done(data.as_deref().filter(|d| d.len() == size));
            }
            Status::Stopped => {
                println!("\n[the story has ended]");
                break;
            }
            Status::Fault(f) => bail!(
                "emulation fault after {} instructions: {f}",
                vm.instruction_count()
            ),
        }
    }
    Ok(())
}

fn next_free_save() -> PathBuf {
    (1..)
        .map(|n| PathBuf::from(format!("wonderland-{n}.sav")))
        .find(|p| !p.exists())
        .unwrap()
}

/// Debug: list what the player carries, wears, and sees here.
fn dump_objects(vm: &Vm, room: u16) {
    let nouns = wl_vm::state::dictionary_bank(vm.dictionary(), 6);
    let adjs = wl_vm::state::dictionary_bank(vm.dictionary(), 5);
    let w = wl_vm::World::new(vm);
    let name = |o: &wl_vm::Object| {
        let a: Vec<String> = w
            .adjectives(o.id)
            .iter()
            .filter_map(|&n| adjs.get(n as usize).cloned())
            .collect();
        format!(
            "{} {}",
            a.join("/"),
            nouns.get(o.id as usize - 1).cloned().unwrap_or_default()
        )
    };
    println!("[{} objects]", w.count());
    for (label, list) in [
        ("carried", w.carried()),
        ("worn", w.worn()),
        ("here", w.in_room(room)),
    ] {
        let names: Vec<String> = list
            .iter()
            .map(|o| format!("{} ({})", name(o), o.id))
            .collect();
        println!("[{label}: {}]", names.join(", "));
    }
    // Everything whose parent is this room, listed or not.
    let all: Vec<String> = w
        .objects()
        .filter(|o| o.parent == room && o.id != room)
        .map(|o| {
            format!(
                "{} ({}, flags {:#04x}{})",
                name(&o),
                o.id,
                o.flags,
                if o.unlisted { ", unlisted" } else { "" }
            )
        })
        .collect();
    println!("[in room: {}]", all.join(", "));
    if let Ok(words) = std::env::var("WL_FIND") {
        // Debugging: property records of the objects named.
        for (i, n) in nouns.iter().enumerate() {
            if words.split(',').any(|w| w.eq_ignore_ascii_case(n)) {
                let id = i as u16 + 1;
                if let Some(o) = w.object(id) {
                    let at = vm.properties() as usize + 14 * id as usize;
                    let rec = &vm.memory()[at..at + 14];
                    println!(
                        "[{n} ({id}): parent {}, flags {:#04x}, record {:02x?}]",
                        o.parent, o.flags, rec
                    );
                }
            }
        }
    }
}
