//! Needs the game data: skipped unless WONDERLAND_DATA names the folder.

use wl_data::Archive;
use wl_data::picture::{self, Set};

#[test]
fn both_picture_sets_load() {
    let Some(dir) = std::env::var_os("WONDERLAND_DATA") else {
        return;
    };
    let archive = Archive::open(std::path::Path::new(&dir)).unwrap();
    let vga = picture::load_from(&archive, "bank", Set::Vga).unwrap();
    let ega = picture::load_from(&archive, "bank", Set::Ega).unwrap();
    assert_eq!(vga.name, "bank");
    assert_eq!(ega.name, "Bank");
    assert_ne!(vga.palette, ega.palette);
    // Animated in VGA only.
    assert!(picture::load_from(&archive, "catter", Set::Vga).unwrap().animation.is_some());
    assert!(picture::load_from(&archive, "catter", Set::Ega).unwrap().animation.is_none());
    // No EGA version: the VGA one.
    assert_eq!(picture::load_from(&archive, "well3", Set::Ega).unwrap().name, "well3");
}
