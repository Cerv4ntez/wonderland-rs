//! The game's music: standard MIDI files in the archive (`t-cat`, `t-mus`,
//! …), played through a General MIDI SoundFont.
//!
//! The scores carry no tempo event, so they would play at the MIDI default
//! of 120 bpm. The tempos below are the ones Magnetic's sound support uses
//! for Wonderland.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rustysynth::{MidiFile, MidiFileSequencer, SoundFont, Synthesizer, SynthesizerSettings};

/// Beats per minute of each score.
const TEMPOS: [(&str, f64); 6] = [
    ("t-mus", 180.0),
    ("t-cat", 90.0),
    ("t-croq", 120.0),
    ("t-pal", 120.0),
    ("t-madt", 120.0),
    ("t-crt", 100.0),
];

struct Shared {
    sequencer: MidiFileSequencer,
    volume: f32,
    playing: bool,
    left: Vec<f32>,
    right: Vec<f32>,
}

pub struct Player {
    shared: Arc<Mutex<Shared>>,
    _stream: cpal::Stream,
}

impl Player {
    /// Open the sound output with the first SoundFont found; `None` (and
    /// a message on stderr) if there is no SoundFont or no sound device.
    pub fn new(volume: f64) -> Option<Self> {
        let Some(path) = soundfont() else {
            eprintln!("wonderland: no SoundFont found, music is off (set WONDERLAND_SOUNDFONT)");
            return None;
        };
        let sf = std::fs::File::open(&path)
            .map_err(|e| e.to_string())
            .and_then(|mut f| SoundFont::new(&mut f).map_err(|e| format!("{e:?}")))
            .map_err(|e| eprintln!("wonderland: SoundFont {}: {e}", path.display()))
            .ok()?;

        let (device, supported) = output_device()?;
        let config: cpal::StreamConfig = supported.into();
        let channels = config.channels as usize;
        let settings = SynthesizerSettings::new(config.sample_rate as i32);
        let synth = Synthesizer::new(&Arc::new(sf), &settings)
            .map_err(|e| eprintln!("wonderland: synthesizer: {e:?}"))
            .ok()?;

        let shared = Arc::new(Mutex::new(Shared {
            sequencer: MidiFileSequencer::new(synth),
            volume: volume as f32,
            playing: false,
            left: Vec::new(),
            right: Vec::new(),
        }));
        let s = shared.clone();
        let stream = device
            .build_output_stream(
                config,
                move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    let Ok(mut s) = s.lock() else {
                        data.fill(0.0);
                        return;
                    };
                    if !s.playing {
                        data.fill(0.0);
                        return;
                    }
                    let frames = data.len() / channels;
                    let Shared {
                        sequencer,
                        left,
                        right,
                        volume,
                        ..
                    } = &mut *s;
                    left.resize(frames, 0.0);
                    right.resize(frames, 0.0);
                    sequencer.render(left, right);
                    for (i, frame) in data.chunks_mut(channels).enumerate() {
                        for (c, out) in frame.iter_mut().enumerate() {
                            let v = if c % 2 == 0 { left[i] } else { right[i] };
                            *out = v * *volume;
                        }
                    }
                },
                |e| eprintln!("wonderland: sound: {e}"),
                None,
            )
            .map_err(|e| eprintln!("wonderland: sound output: {e}"))
            .ok()?;
        stream.play().ok()?;
        Some(Player {
            shared,
            _stream: stream,
        })
    }

    /// Play score `name` (its bytes from the archive) once.
    pub fn play(&self, name: &str, bytes: &[u8]) {
        let midi = match MidiFile::new(&mut Cursor::new(bytes)) {
            Ok(m) => Arc::new(m),
            Err(e) => {
                eprintln!("wonderland: score {name}: {e:?}");
                return;
            }
        };
        let bpm = TEMPOS
            .iter()
            .find(|(n, _)| *n == name)
            .map_or(120.0, |t| t.1);
        if let Ok(mut s) = self.shared.lock() {
            s.sequencer.play(&midi, false);
            s.sequencer.set_speed(bpm / 120.0);
            s.playing = true;
        }
    }

    pub fn stop(&self) {
        if let Ok(mut s) = self.shared.lock() {
            s.sequencer.stop();
            s.playing = false;
        }
    }

    pub fn set_volume(&self, volume: f64) {
        if let Ok(mut s) = self.shared.lock() {
            s.volume = volume as f32;
        }
    }
}

/// The PulseAudio (or PipeWire's PulseAudio) output if there is one,
/// else the platform's default.
fn output_device() -> Option<(cpal::Device, cpal::SupportedStreamConfig)> {
    let mut hosts = Vec::new();
    #[cfg(target_os = "linux")]
    if let Ok(h) = cpal::host_from_id(cpal::HostId::PulseAudio) {
        hosts.push(h);
    }
    hosts.push(cpal::default_host());
    hosts.into_iter().find_map(|h| {
        let d = h.default_output_device()?;
        let c = d.default_output_config().ok()?;
        Some((d, c))
    })
}

/// `WONDERLAND_SOUNDFONT`, else a General MIDI SoundFont in the usual places.
fn soundfont() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("WONDERLAND_SOUNDFONT") {
        return Some(PathBuf::from(p));
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(Path::new(&home).join(".local/share/soundfonts"));
    }
    dirs.extend(
        [
            "/usr/share/soundfonts",
            "/usr/share/sounds/sf2",
            "/usr/local/share/soundfonts",
        ]
        .map(PathBuf::from),
    );
    let preferred = ["FluidR3_GM.sf2", "default.sf2", "GeneralUser GS.sf2"];
    for d in &dirs {
        for name in preferred {
            let p = d.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    dirs.iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sf2")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every score parses and makes sound (needs WONDERLAND_DATA and a SoundFont).
    #[test]
    fn scores_play() {
        let (Some(dir), Some(sf)) = (std::env::var_os("WONDERLAND_DATA"), soundfont()) else {
            return;
        };
        let archive = wl_data::Archive::open(Path::new(&dir)).unwrap();
        let sf = Arc::new(SoundFont::new(&mut std::fs::File::open(sf).unwrap()).unwrap());
        for (name, bpm) in TEMPOS {
            let e = archive.find(wl_data::Kind::Data, name).next().expect(name);
            let midi = Arc::new(MidiFile::new(&mut Cursor::new(archive.bytes(e))).expect(name));
            assert!(midi.get_length() > 5.0, "{name} is {} s", midi.get_length());
            let synth = Synthesizer::new(&sf, &SynthesizerSettings::new(22050)).unwrap();
            let mut seq = MidiFileSequencer::new(synth);
            seq.play(&midi, false);
            seq.set_speed(bpm / 120.0);
            let (mut l, mut r) = (vec![0.0; 22050 * 4], vec![0.0; 22050 * 4]);
            seq.render(&mut l, &mut r);
            let peak = l.iter().chain(&r).fold(0f32, |m, v| m.max(v.abs()));
            assert!(peak > 0.01, "{name} is silent");
        }
    }
}
