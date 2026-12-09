//! Runs when WONDERLAND_DATA names the game folder.

use wl_data::animation::Player;
use wl_data::{Archive, picture};

#[test]
fn every_animation_decodes_and_plays() {
    let Some(dir) = std::env::var_os("WONDERLAND_DATA") else {
        return;
    };
    let archive = Archive::open(std::path::Path::new(&dir)).unwrap();
    let mut animated = 0;
    for (data, tree) in picture::picture_entries(&archive) {
        let p = picture::decode(&data.name, archive.bytes(tree), archive.bytes(data)).unwrap();
        let Some(anim) = &p.animation else { continue };
        animated += 1;
        let mut player = Player::new(anim, &p.name);
        let mut ticks = 0;
        while let Some(frames) = player.tick(anim) {
            ticks += 1;
            for f in frames {
                if let Some(i) = f.frame {
                    assert!(i < anim.frames.len());
                }
            }
            assert!(ticks < 100_000, "{} never ends", p.name);
        }
        eprintln!(
            "{:8} {:3} frames {:5} ticks",
            p.name,
            anim.frames.len(),
            ticks
        );
    }
    assert!(animated > 20, "only {animated} animations");
}
