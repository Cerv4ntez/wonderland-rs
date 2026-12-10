//! Runs the real story. Needs the game data, so it is skipped unless
//! WONDERLAND_DATA names the game folder (the one with TWO.RSC).

use wl_data::Archive;
use wl_vm::{Direction, Event, Status, Story, Vm};

fn vm() -> Option<Vm> {
    let dir = std::env::var_os("WONDERLAND_DATA")?;
    let archive = Archive::open(std::path::Path::new(&dir)).expect("game data");
    Some(Vm::new(Story::from_archive(&archive).expect("story"), 1))
}

/// Run until the story wants input; return its events.
fn until_input(vm: &mut Vm) -> Vec<Event> {
    let mut events = Vec::new();
    loop {
        let s = vm.run(1_000_000);
        events.extend(vm.take_events());
        match s {
            Status::Running => continue,
            Status::NeedLine => return events,
            other => panic!("unexpected status {other:?}"),
        }
    }
}

#[test]
fn starts_on_the_river_bank_and_walks() {
    let Some(mut vm) = vm() else { return };
    let start = until_input(&mut vm);
    assert!(
        start
            .iter()
            .any(|e| matches!(e, Event::Location { room: 1, exits }
        if exits.iter().any(|x| x.direction == Direction::SouthWest && x.room == 2)))
    );

    vm.send_line("graphics");
    let ev = until_input(&mut vm);
    assert!(ev.contains(&Event::Picture("bank".into())), "{ev:?}");

    vm.send_line("sw");
    let ev = until_input(&mut vm);
    assert!(
        ev.iter()
            .any(|e| matches!(e, Event::Location { room: 2, .. }))
    );
    assert!(ev.contains(&Event::Picture("lane".into())));

    let worn: Vec<u16> = wl_vm::World::new(&vm).worn().iter().map(|o| o.id).collect();
    assert_eq!(worn, [152, 153, 154]);

    assert_eq!(vm.score(), (0, 501));

    // Alice's dress is blue: the first adjective of object 152.
    let world = wl_vm::World::new(&vm);
    let adjectives = wl_vm::state::dictionary_bank(vm.dictionary(), 5);
    let first = world
        .adjectives(152)
        .first()
        .map(|&a| adjectives[a as usize].clone());
    assert_eq!(first.as_deref(), Some("blue"));
}

#[test]
fn undo_takes_back_a_move() {
    let Some(mut vm) = vm() else { return };
    until_input(&mut vm);
    vm.send_line("sw");
    until_input(&mut vm);
    vm.send_line("e"); // a hedge: still in the lane
    until_input(&mut vm);
    vm.send(wl_vm::Input::Undo);
    let ev = until_input(&mut vm);
    let text: String = ev
        .iter()
        .filter_map(|e| {
            if let Event::Text(t) = e {
                Some(t.as_str())
            } else {
                None
            }
        })
        .collect();
    assert!(text.contains("Previous turn undone"), "{text}");
}

#[test]
fn tells_what_can_be_examined_without_changing_the_game() {
    let Some(mut vm) = vm() else { return };
    until_input(&mut vm);
    vm.send_line("sw");
    until_input(&mut vm);
    let before = vm.memory().to_vec();
    // The country lane has a stile; the river is back at the bank.
    assert!(vm.can_examine("stile"));
    assert!(!vm.can_examine("river"));
    assert!(!vm.can_examine("xyzzy"));
    assert_eq!(vm.memory(), &before[..]);
}

#[test]
fn saves_from_a_copy_and_restores() {
    let Some(mut vm) = vm() else { return };
    until_input(&mut vm);
    vm.send_line("sw");
    until_input(&mut vm);
    let before = vm.memory().to_vec();
    let saved = vm.saved_game().expect("a saved game");
    assert_eq!(vm.memory(), &before[..]);

    // The same bytes as the story's own save.
    vm.send_line("save");
    let Status::Save(bytes) = vm.run(1_000_000) else {
        panic!("no save")
    };
    assert_eq!(bytes, saved);
    vm.save_done(true);
    until_input(&mut vm);

    // Walk back to the bank, then restore: back in the lane.
    vm.send_line("ne");
    until_input(&mut vm);
    vm.send_line("restore");
    let Status::Load(size) = vm.run(1_000_000) else {
        panic!("no load")
    };
    assert_eq!(size, saved.len());
    assert!(vm.load_done(Some(&saved)));
    let events = until_input(&mut vm);
    let room = events.iter().rev().find_map(|e| match e {
        Event::Location { room, .. } => Some(*room),
        _ => None,
    });
    assert_eq!(room, Some(2));
}

#[test]
fn tells_which_verbs_do_something() {
    let Some(mut vm) = vm() else { return };
    until_input(&mut vm);
    let idle = vm.idle_state();
    let works = |vm: &Vm, idle: &wl_vm::IdleState, cmd: &str| vm.does_something(cmd, idle);
    assert!(works(&vm, &idle, "listen to river"));
    assert!(works(&vm, &idle, "drink river"));
    assert!(!works(&vm, &idle, "eat river"));
    assert!(!works(&vm, &idle, "take river"));
    assert!(!works(&vm, &idle, "take emily"));
    assert!(!works(&vm, &idle, "read river"));
    vm.send_line("e");
    until_input(&mut vm);
    let idle = vm.idle_state();
    assert!(works(&vm, &idle, "take pears"));
    assert!(!works(&vm, &idle, "climb tree"));
    assert!(!works(&vm, &idle, "open tree"));
    assert!(!works(&vm, &idle, "remove pears"));
    assert!(!works(&vm, &idle, "examine but"));
    vm.send_line("w");
    until_input(&mut vm);
    vm.send_line("sw");
    until_input(&mut vm);
    let idle = vm.idle_state();
    assert!(works(&vm, &idle, "climb stile"));
    assert!(!works(&vm, &idle, "eat stile"));
}

#[test]
fn looks_into_other_rooms_without_going_there() {
    let Some(mut vm) = vm() else { return };
    until_input(&mut vm);
    let before = vm.memory().to_vec();
    let looked = vm.look_in(4).expect("a description");
    assert_eq!(vm.memory(), &before[..]);
    // The same as on going there (room 4 is east of the start).
    vm.send_line("e");
    let went: String = until_input(&mut vm)
        .into_iter()
        .filter_map(|e| match e {
            Event::Text(t) => Some(t),
            _ => None,
        })
        .collect();
    let heading = |t: &str| t.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string);
    assert!(heading(&looked).is_some());
    assert_eq!(heading(&looked), heading(&went));
}
