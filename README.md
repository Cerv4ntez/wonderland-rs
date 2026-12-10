# wonderland-rs

A new desktop front end, written in Rust with GTK 4 / libadwaita, for the
1990 MS-DOS "Magnetic Windows" release of Magnetic Scrolls' *Wonderland*.
It plays the game from the player's own copy of the original data files;
no game data is included or needed to build it.

The layout follows the original Magnetic Windows screen (picture, story
text, compass, item lists, map), rebuilt for high-resolution screens with
the desktop's own fonts.

## Running

```sh
cargo run --release -p wonderland -- /path/to/Wonder   # the folder with TWO.RSC
```

Without an argument the app offers, on first start, to import the game:
its folder (the one with `TWO.RSC`, or a folder above it) or a ZIP
archive of it, chosen or dropped on the window. The files are checked,
joined into one and kept as `~/.local/share/wonderland-rs/wonderland.dat`,
so the original copy is not needed afterwards. (A folder named on the
command line is played from there, without importing it.)

### Packages

Each [release](https://github.com/Cerv4ntez/wonderland-rs/releases)
has packages for Arch Linux and for Debian 13 / Ubuntu 25.04 and later
(older releases lack libadwaita 1.6). They hold the app only: the game
is imported on first start as above.

```sh
sudo pacman -U wonderland-rs-*.pkg.tar.zst   # Arch
sudo apt install ./wonderland-rs_*.deb       # Debian, Ubuntu
```

For the music, install a General MIDI soundfont too (`soundfont-fluid`
on Arch, `fluid-soundfont-gm` on Debian). The PKGBUILD is in
`packaging/arch`; the packages are built by `.github/workflows/release.yml`
when a `v*` tag is pushed.

### From source

```sh
cargo install --path crates/wonderland
sed "s|^Exec=wonderland|Exec=$HOME/.cargo/bin/wonderland|" \
    data/io.github.wonderland_rs.Wonderland.desktop \
    > ~/.local/share/applications/io.github.wonderland_rs.Wonderland.desktop
mkdir -p ~/.local/share/icons
cp -r data/icons/hicolor ~/.local/share/icons/
```

The icon (`data/icons`) is drawn for this project: a pocket watch with
a rabbit's ears behind it, nothing taken from the game.

Shortcuts: Ctrl+Z undo, Ctrl+S save, Ctrl+O restore, Ctrl+M map,
F1 hints, F9 sidebar, Ctrl+, preferences; Up and Down in the command
line step through the commands typed so far. Items in the sidebar can be
clicked to examine them; their menu offers other actions. In the text,
the things at hand and the ways out are shown in yellow, and the room's
details (scenery) in blue; they stay so after leaving the room: click one to
examine it or go there, or right-click it for a menu of what can be
done with it: the app tries each of a list of common verbs on a copy of
the game and offers the ones that do something. The score is shown in
the header bar.

The game saves itself whenever the player enters another room, and the
app takes up the newest save when it starts. Restore Game shows every save
on a timeline, by day, with the room, its picture, the time and the
score; a button there restores from a file instead, also a save of the
original program. Saves are kept in `~/.local/share/wonderland-rs/saves`
(the newest 40 autosaves, and every save made by the player).

Music needs a General MIDI SoundFont, such as `FluidR3_GM.sf2` (found in
`/usr/share/soundfonts`, `/usr/share/sounds/sf2` or
`~/.local/share/soundfonts`, or named by `WONDERLAND_SOUNDFONT`).
Preferences (story font and size, full room descriptions on every visit,
VGA or EGA pictures, picture scaling, animations, music) are
kept in `~/.config/wonderland-rs/settings`.

## Game files

The game's data files are copyrighted and are **not** part of this
repository: the app reads them at run time from the player's own copy.
`.gitignore` excludes them, and a pre-commit hook in `.githooks/` refuses
anything that is not source code. Enable it in a fresh clone with
`git config core.hooksPath .githooks`.

## Crates

| crate        | purpose                                                         |
|--------------|-----------------------------------------------------------------|
| `wl-data`    | resource archive, pictures, animations, icons, map, hints       |
| `wl-vm`      | the story engine: 68000 subset + A-line traps, game state       |
| `wonderland` | the GTK 4 / libadwaita app                                      |
| `wl-play`    | plain terminal front end, for testing the engine                |
| `wl-extract` | `wl-extract <dir> list \| pictures \| icons \| map \| raw <out>` |

Tests that need the game data run when `WONDERLAND_DATA` names the folder:
`WONDERLAND_DATA=/path/to/Wonder cargo test --release`.

## Building on existing work

- **Magnetic** by Niclas Karlsson, David Kinder, Stefan Meier and Paul
  David Doherty (GPL-2.0-or-later), <https://github.com/DavidKinder/Magnetic>.
  `wl-vm` is a port of its `emu.c`, restricted to version-4 games, and
  `Story` uses XtractMW's layout constants. The port was checked against
  the C original by running both on the same command script with the same
  random seed: the transcripts match.
- **dMagnetic** by Thomas Dettbarn (BSD-2-Clause),
  <https://www.dettus.net/dMagnetic/>: the archive layout and picture
  decoding in `wl-data`.
- **rustysynth** and **cpal** play the music.

## What was worked out here

Things neither project documents, found by tracing the story and reading
the data. Details are in the doc comments of the named files.

- **Map tables** (`wl-data/src/map.rs`): `maplev`/`maporg`/`maptok` give
  each location's sheet, position and tile; `mapdat` gives a *connection
  id* per compass direction; `mapexi` holds one polyline (or marker) per
  connection id; `mapcdt`/`mapcdr`/`mapcdo` name the areas. Map location
  *n* is room *n*+1.
- **Magnetic Windows requests** (trap A0DF; `wl-vm/src/vm.rs`). A1 points
  at `u16 LE length, type, data`. Besides the known 7 (picture), 10 (open
  window) and 13 (music), the story sends:
  - type 3, `room, n, n × (direction, room)`: the player is now in `room`
    with these exits (0–7 = N…NW, 8/9 up/down, 10/11 in/out);
  - type 1, same layout: the exits of `room` changed;
  - type 2, one byte, at start-up: not yet understood.
- **Pictures are off** until the story receives the command `graphics`;
  the app sends it by itself. A room's picture is sent only on the first
  visit, so the app remembers them.
- **Objects** (`wl-vm/src/state.rs`): object *n*'s name is word *n*−1 of
  dictionary bank 6, its icon is `ic<n>`; flags 0x04 worn, 0x08 body part,
  0x40 room, 0x80 hidden; parent 0 is the player. Its adjectives are the
  *n*-th zero-terminated list in the table the story hands to its
  dictionary lookup (trap A0FF, register A0), each byte being a word
  index in bank 5 plus 4.
- **Score**: a big-endian word at 0x0C20 in story memory (found by
  watching memory as the score changes, and checked by changing it and
  asking the story for the score).
- **What can be examined**: the app tries "examine <word>" for the words
  of the text on a copy of the machine (`Vm::probe`) and keeps the words
  the parser does not turn down. The refusals are told apart by the
  number of the message the story prints (`Story::refusals`).
- **What a verb does** (`Vm::outcome`): a command is tried on a copy;
  it does something if it moves the player, or if its reply says more
  than framing (`Story::framing`) and either changes where things are,
  their flags or the score (beyond what a turn of waiting changes) or is
  not one of the stock refusals (`Story::failures`). Verbs with the same
  outcome are offered once.
- **The player's room**: a big-endian word at 0x0B3E (found by comparing
  memory in several rooms). Setting it on a copy of the machine and
  asking it to "look" gives any room's heading (`Vm::look_in`), which
  names the rooms on the map; a room that is dark without a light is
  named by its own noun and adjective until its heading is seen.
- **Picture sets**: the MS-DOS archive holds every picture twice. The
  VGA set (16 colours of 512 per picture, names in lower case such as
  `bank`, animated where there is an animation) is byte for byte the
  same as the Amiga release's; the EGA set (the 16 fixed EGA colours,
  names capitalised such as `Bank`, never animated) lacks six pictures.
  Still versions of a few animated pictures are named in capitals.
- **Animations** (`wl-data/src/animation.rs`): after the picture's
  bitstream come frames coded like the picture itself (with the same
  Huffman tree) and each with a transparent colour, then position tables
  and a command script in the layout Magnetic reads from its own files.
- **Music**: `t-mus`, `t-cat`, `t-croq`, `t-pal`, `t-madt` and `t-crt`
  are standard MIDI files without tempo events; the story names them in
  request 13.
- **Hints**: `helpee` (index) and `helpxt` (texts), layout as read by
  Magnetic's HintLink (`wl-data/src/hints.rs`).
- The story's text has stray spaces before punctuation and ends prompts with a
  backspace; the C original prints the same. The app tidies them.

## Roadmap

1. [x] Archive reader, picture decoder
2. [x] Icons, map and exit data
3. [x] `wl-vm`: the story engine, checked against Magnetic
4. [x] `wl-play`: terminal front end
5. [x] `wonderland`: GTK app with picture, text, compass, item lists, map
6. [x] Hints, music, animations, adjectives in item names, preferences
7. [ ] Type-2 request (one byte at start-up) is still not understood
8. [ ] The meaning of two words in the animation tables (see
       `animation.rs`); the script's command 04
9. [ ] A menu entry to import the game again or replace it
10. [ ] Music with the Amiga release's own instruments (its scores are
        MIDI files with other arrangements, and 21 sampled instruments;
        which part plays on which instrument is not known yet). Its
        pictures and icons are the same as the MS-DOS VGA ones

## License

GPL-2.0-or-later; see `LICENSE`.
