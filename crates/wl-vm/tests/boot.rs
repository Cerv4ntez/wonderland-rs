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
