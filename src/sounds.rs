use rodio::buffer::SamplesBuffer;
use rodio::{ChannelCount, DeviceSinkBuilder, Player, SampleRate, Source};
use std::f32::consts::TAU;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use crate::launch_timeline::{CARTRIDGE_INSERTED, LAUNCH_END, ZOOM_END, ZOOM_START};

const SAMPLE_RATE: u32 = 44_100;
const EFFECT_CUTOFF: f32 = 7_000.0;
const MUSIC_CUTOFF: f32 = 3_000.0;
const FILTER_WARM_UP: usize = 512;

const EFFECT_VOLUME: f32 = 0.22;
const MUSIC_VOLUME: f32 = 0.05;
const FADE_INTERVAL: Duration = Duration::from_millis(20);
const FADE_STEP: f32 = MUSIC_VOLUME / 18.0;

const EIGHTHS_PER_BAR: usize = 8;
const EIGHTH_SECONDS: f32 = 0.3125;
const SWING: f32 = 0.16;
const ECHO_DELAY: f32 = 3.0 * EIGHTH_SECONDS;

const LEAD: &str = "
    .  .  A4 C5 E5 -  -  D5 | B4 -  -  -  -  .  .  .
    .  .  F4 A4 C5 -  -  B4 | G4 -  -  -  -  .  .  .
    .  .  A4 C5 E5 -  -  G5 | D5 -  -  -  B4 -  G4 -
    A4 -  C5 -  B4 -  D5 -  | C5 -  -  -  -  .  D5 E5
    G5 -  E5 -  C5 -  D5 E5 | D5 -  -  -  B4 -  -  .
    .  .  C5 D5 E5 -  C5 -  | G4 -  -  -  -  -  .  .
    G5 -  E5 -  C5 -  D5 E5 | G5 -  -  -  D5 -  -  .
    F5 -  E5 -  D5 -  C5 -  | D5 -  -  -  B4 -  -  .
";

const BASS: &str = "
    F2 -  -  -  .  F2 C3 -  | E2 -  -  -  .  E2 B2 -
    D3 -  -  -  .  D3 A2 -  | C3 -  -  -  .  C3 G2 -
    F2 -  -  -  .  F2 C3 -  | E2 -  -  -  .  E2 B2 -
    D3 -  -  .  G2 -  -  .  | C3 -  -  -  .  C3 G2 -
    A2 -  -  -  .  A2 E3 -  | E2 -  -  -  .  E2 B2 -
    F2 -  -  -  .  F2 C3 -  | C3 -  -  -  .  C3 G2 -
    A2 -  -  -  .  A2 E3 -  | E2 -  -  -  .  E2 B2 -
    D3 -  -  -  .  D3 A2 -  | G2 -  -  -  .  G2 D3 -
";

const HARMONY: &str = "
    A3 C4 E4 C4 .  E4 C4 .  | G3 B3 D4 B3 .  D4 B3 .
    F3 A3 C4 A3 .  C4 A3 .  | E3 G3 B3 G3 .  B3 G3 .
    A3 C4 E4 C4 .  E4 C4 .  | G3 B3 D4 B3 .  D4 B3 .
    F3 A3 C4 A3 F3 B3 D4 B3 | E3 G3 B3 G3 .  B3 G3 .
    G3 C4 E4 C4 .  E4 C4 .  | G3 B3 D4 B3 .  D4 B3 .
    A3 C4 E4 C4 .  E4 C4 .  | E3 G3 B3 G3 .  B3 G3 .
    G3 C4 E4 C4 .  E4 C4 .  | G3 B3 D4 B3 .  D4 B3 .
    F3 A3 C4 A3 .  C4 A3 .  | F3 C4 D4 C4 F3 B3 D4 B3
";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    NextRom,
    PreviousRom,
    SelectFolder,
    SwitchOn,
    SwitchOff,
    Launch,
    Error,
}

enum Command {
    Play(Effect),
    SetMuted(bool),
    SetMusicActive(bool),
    Stop,
}

pub struct Sounds {
    commands: Sender<Command>,
}

impl Sounds {
    pub fn spawn(muted: bool) -> Self {
        let (commands, receiver) = mpsc::channel();
        thread::spawn(move || run_mixer(receiver, muted));
        Self { commands }
    }

    pub fn play(&self, effect: Effect) {
        self.send(Command::Play(effect));
    }

    pub fn set_muted(&self, muted: bool) {
        self.send(Command::SetMuted(muted));
    }

    pub fn set_music_active(&self, active: bool) {
        self.send(Command::SetMusicActive(active));
    }

    pub fn stop(&self) {
        self.send(Command::Stop);
    }

    fn send(&self, command: Command) {
        self.commands.send(command).ok();
    }
}

fn run_mixer(commands: Receiver<Command>, mut muted: bool) {
    let mut device = match DeviceSinkBuilder::open_default_sink() {
        Ok(device) => device,
        Err(e) => {
            eprintln!("Warning: sounds are not available: {e}");
            return;
        }
    };
    device.log_on_drop(false);

    let music = Player::connect_new(device.mixer());
    music.pause();
    music.set_volume(0.0);
    music.append(LoopedSamples::new(render_music()));

    let mut effects: Vec<Player> = Vec::new();
    let mut music_active = false;
    let mut volume = 0.0;

    loop {
        let target = if music_active && !muted {
            MUSIC_VOLUME
        } else {
            0.0
        };

        let command = if volume == target {
            commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            commands.recv_timeout(FADE_INTERVAL)
        };

        match command {
            Ok(Command::Play(effect)) => {
                effects.retain(|player| !player.empty());
                if !muted {
                    let player = Player::connect_new(device.mixer());
                    player.set_volume(EFFECT_VOLUME);
                    player.append(SamplesBuffer::new(
                        mono(),
                        sample_rate(),
                        render_effect(effect),
                    ));
                    effects.push(player);
                }
            }
            Ok(Command::SetMuted(value)) => {
                muted = value;
                if muted {
                    effects.clear();
                }
            }
            Ok(Command::SetMusicActive(value)) => music_active = value,
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                volume = step_towards(volume, target, FADE_STEP);
                music.set_volume(volume);
                if volume > 0.0 {
                    music.play();
                } else {
                    music.pause();
                }
            }
        }
    }
}

fn step_towards(value: f32, target: f32, step: f32) -> f32 {
    if (target - value).abs() <= step {
        target
    } else {
        value + step.copysign(target - value)
    }
}

fn mono() -> ChannelCount {
    ChannelCount::MIN
}

fn sample_rate() -> SampleRate {
    SampleRate::new(SAMPLE_RATE).unwrap_or(SampleRate::MIN)
}

struct LoopedSamples {
    samples: Vec<f32>,
    position: usize,
}

impl LoopedSamples {
    fn new(samples: Vec<f32>) -> Self {
        Self {
            samples,
            position: 0,
        }
    }
}

impl Iterator for LoopedSamples {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let sample = self.samples.get(self.position).copied()?;
        self.position = (self.position + 1) % self.samples.len();
        Some(sample)
    }
}

impl Source for LoopedSamples {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        mono()
    }

    fn sample_rate(&self) -> SampleRate {
        sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[derive(Clone, Copy)]
struct Envelope {
    volume: f32,
    attack: f32,
    decay: f32,
}

impl Envelope {
    const fn pluck(volume: f32) -> Self {
        Self {
            volume,
            attack: 0.003,
            decay: 1.4,
        }
    }

    const fn sustained(volume: f32) -> Self {
        Self {
            volume,
            attack: 0.004,
            decay: 0.6,
        }
    }

    const fn soft(volume: f32) -> Self {
        Self {
            volume,
            attack: 0.02,
            decay: 0.7,
        }
    }

    fn level(self, elapsed: f32, length: f32) -> f32 {
        let attack = (elapsed / self.attack).min(1.0);
        let decay = (1.0 - elapsed / length).max(0.0).powf(self.decay);
        self.volume * attack * decay
    }
}

#[derive(Clone, Copy)]
enum Wave {
    Pulse(f32),
    Triangle,
}

impl Wave {
    fn value(self, phase: f32) -> f32 {
        match self {
            Wave::Pulse(duty) => {
                let level = if phase < duty { 1.0 } else { -1.0 };
                level - (2.0 * duty - 1.0)
            }
            Wave::Triangle => ((1.0 - 4.0 * (phase - 0.5).abs()) * 8.0).round() / 8.0,
        }
    }
}

struct Voice {
    wave: Wave,
    envelope: Envelope,
    vibrato: f32,
    echo: f32,
}

struct Canvas {
    samples: Vec<f32>,
}

impl Canvas {
    fn new(seconds: f32) -> Self {
        Self {
            samples: vec![0.0; sample_count(seconds)],
        }
    }

    fn pulse(
        &mut self,
        start: f32,
        length: f32,
        (from, to): (f32, f32),
        duty: f32,
        envelope: Envelope,
    ) {
        self.tone(start, length, Wave::Pulse(duty), envelope, |progress| {
            from + (to - from) * progress
        });
    }

    fn tone(
        &mut self,
        start: f32,
        length: f32,
        wave: Wave,
        envelope: Envelope,
        frequency: impl Fn(f32) -> f32,
    ) {
        let mut phase = 0.0;
        self.draw(start, length, envelope, |progress| {
            let value = wave.value(phase);
            phase = (phase + frequency(progress) / SAMPLE_RATE as f32).fract();
            value
        });
    }

    fn noise(&mut self, start: f32, length: f32, (from, to): (f32, f32), envelope: Envelope) {
        let mut shift_register: u16 = 0x7FFF;
        let mut phase = 0.0;
        self.draw(start, length, envelope, |progress| {
            phase += (from + (to - from) * progress) / SAMPLE_RATE as f32;
            while phase >= 1.0 {
                phase -= 1.0;
                let feedback = (shift_register ^ (shift_register >> 1)) & 1;
                shift_register = (shift_register >> 1) | (feedback << 14);
            }
            if shift_register & 1 == 0 { 1.0 } else { -1.0 }
        });
    }

    fn draw(
        &mut self,
        start: f32,
        length: f32,
        envelope: Envelope,
        mut wave: impl FnMut(f32) -> f32,
    ) {
        let first = sample_count(start);
        let count = sample_count(length);
        let total = self.samples.len();
        for index in 0..count {
            let progress = index as f32 / count as f32;
            self.samples[(first + index) % total] +=
                wave(progress) * envelope.level(progress * length, length);
        }
    }

    fn finish(mut self, cutoff: f32) -> Vec<f32> {
        let smoothing = 1.0 - (-TAU * cutoff / SAMPLE_RATE as f32).exp();
        let warm_up = self.samples.len().saturating_sub(FILTER_WARM_UP);
        let mut level = self.samples[warm_up..]
            .iter()
            .fold(0.0, |level, sample| level + (sample - level) * smoothing);
        for sample in &mut self.samples {
            level += (*sample - level) * smoothing;
            *sample = level;
        }
        self.samples
    }
}

fn sample_count(seconds: f32) -> usize {
    (seconds * SAMPLE_RATE as f32).round() as usize
}

fn render_effect(effect: Effect) -> Vec<f32> {
    match effect {
        Effect::NextRom => render_notes(&["E5", "A5"], 0.045, 0.09),
        Effect::PreviousRom => render_notes(&["A5", "E5"], 0.045, 0.09),
        Effect::SelectFolder => render_notes(&["C5", "E5", "G5"], 0.05, 0.12),
        Effect::SwitchOn => render_notes(&["E5", "B5"], 0.06, 0.12),
        Effect::SwitchOff => render_notes(&["B5", "E5"], 0.06, 0.12),
        Effect::Launch => render_launch(),
        Effect::Error => render_error(),
    }
}

fn render_notes(notes: &[&str], spacing: f32, last_length: f32) -> Vec<f32> {
    let last_start = spacing * (notes.len() - 1) as f32;
    let mut canvas = Canvas::new(last_start + last_length);
    draw_notes(&mut canvas, notes, 0.0, spacing, last_length);
    canvas.finish(EFFECT_CUTOFF)
}

fn draw_notes(canvas: &mut Canvas, notes: &[&str], start: f32, spacing: f32, last_length: f32) {
    for (index, note) in notes.iter().enumerate() {
        let is_last = index + 1 == notes.len();
        let length = if is_last { last_length } else { spacing };
        if let Some(frequency) = note_frequency(note) {
            canvas.pulse(
                start + spacing * index as f32,
                length,
                (frequency, frequency),
                0.25,
                Envelope::pluck(0.6),
            );
        }
    }
}

fn render_error() -> Vec<f32> {
    let mut canvas = Canvas::new(0.32);
    for start in [0.0, 0.15] {
        canvas.pulse(start, 0.14, (180.0, 120.0), 0.5, Envelope::sustained(0.6));
    }
    canvas.finish(EFFECT_CUTOFF)
}

fn render_launch() -> Vec<f32> {
    let inserted = CARTRIDGE_INSERTED.as_secs_f32();
    let zoom_start = ZOOM_START.as_secs_f32();
    let zoom_end = ZOOM_END.as_secs_f32();
    let zoom_length = zoom_end - zoom_start;
    let end = LAUNCH_END.as_secs_f32();

    let mut canvas = Canvas::new(end);

    let slide = Envelope {
        volume: 0.3,
        attack: 0.45,
        decay: 0.3,
    };
    canvas.noise(0.0, inserted - 0.02, (2_500.0, 8_000.0), slide);

    canvas.noise(inserted, 0.09, (1_400.0, 500.0), Envelope::pluck(0.5));
    canvas.pulse(inserted, 0.1, (150.0, 60.0), 0.5, Envelope::pluck(0.45));

    let zoom = Envelope {
        volume: 0.2,
        attack: 0.35,
        decay: 0.4,
    };
    canvas.pulse(zoom_start, zoom_length, (110.0, 880.0), 0.125, zoom);
    canvas.noise(zoom_start, zoom_length, (1_000.0, 9_000.0), zoom);

    draw_notes(&mut canvas, &["G4", "C5", "E5", "G5"], zoom_end + 0.02, 0.085, 0.3);
    draw_notes(&mut canvas, &["E5", "C6"], end - 0.3, 0.07, 0.23);
    canvas.finish(EFFECT_CUTOFF)
}

fn render_music() -> Vec<f32> {
    let eighths = LEAD.matches('|').count() * 2 * EIGHTHS_PER_BAR;
    let mut canvas = Canvas::new(eighths as f32 * EIGHTH_SECONDS);

    draw_track(
        &mut canvas,
        &parse_track(LEAD),
        &Voice {
            wave: Wave::Pulse(0.5),
            envelope: Envelope::soft(0.2),
            vibrato: 0.006,
            echo: 0.3,
        },
    );
    draw_track(
        &mut canvas,
        &parse_track(BASS),
        &Voice {
            wave: Wave::Triangle,
            envelope: Envelope::soft(0.42),
            vibrato: 0.0,
            echo: 0.0,
        },
    );
    draw_track(
        &mut canvas,
        &parse_track(HARMONY),
        &Voice {
            wave: Wave::Pulse(0.25),
            envelope: Envelope::pluck(0.1),
            vibrato: 0.0,
            echo: 0.35,
        },
    );

    for eighth in 0..eighths {
        let start = eighth_start(eighth);
        match eighth % 8 {
            0 | 5 => canvas.tone(
                start,
                0.12,
                Wave::Triangle,
                Envelope::pluck(0.3),
                |progress| 110.0 - 65.0 * progress,
            ),
            2 | 6 => canvas.noise(start, 0.08, (5_000.0, 3_000.0), Envelope::pluck(0.06)),
            _ => canvas.noise(start, 0.03, (12_000.0, 12_000.0), Envelope::pluck(0.025)),
        }
    }
    canvas.finish(MUSIC_CUTOFF)
}

fn eighth_start(eighth: usize) -> f32 {
    let delay = if eighth % 2 == 1 { SWING } else { 0.0 };
    (eighth as f32 + delay) * EIGHTH_SECONDS
}

#[derive(Debug, PartialEq)]
struct TrackNote {
    start: usize,
    length: usize,
    frequency: f32,
}

fn parse_track(track: &str) -> Vec<TrackNote> {
    let mut notes: Vec<TrackNote> = Vec::new();
    let mut holding = false;

    for (position, token) in track
        .split_whitespace()
        .filter(|token| *token != "|")
        .enumerate()
    {
        match (token, note_frequency(token)) {
            ("-", _) if holding => {
                if let Some(note) = notes.last_mut() {
                    note.length += 1;
                }
            }
            (_, Some(frequency)) => {
                holding = true;
                notes.push(TrackNote {
                    start: position,
                    length: 1,
                    frequency,
                });
            }
            _ => holding = false,
        }
    }
    notes
}

fn draw_track(canvas: &mut Canvas, notes: &[TrackNote], voice: &Voice) {
    for note in notes {
        let start = eighth_start(note.start);
        let length = eighth_start(note.start + note.length) - start;
        let frequency = |progress: f32| {
            let depth = voice.vibrato * progress.min(0.5);
            note.frequency * (1.0 + depth * (TAU * 5.0 * progress * length).sin())
        };

        canvas.tone(start, length, voice.wave, voice.envelope, frequency);
        if voice.echo > 0.0 {
            let echo = Envelope {
                volume: voice.envelope.volume * voice.echo,
                ..voice.envelope
            };
            canvas.tone(start + ECHO_DELAY, length, voice.wave, echo, frequency);
        }
    }
}

fn note_frequency(name: &str) -> Option<f32> {
    let mut characters = name.chars();
    let semitone = match characters.next()? {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let octave = i32::try_from(characters.next()?.to_digit(10)?).ok()?;
    let semitones_from_a4 = (octave - 4) * 12 + semitone - 9;
    Some(440.0 * 2f32.powf(semitones_from_a4 as f32 / 12.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EFFECTS: [Effect; 7] = [
        Effect::NextRom,
        Effect::PreviousRom,
        Effect::SelectFolder,
        Effect::SwitchOn,
        Effect::SwitchOff,
        Effect::Launch,
        Effect::Error,
    ];

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0, |peak, sample| peak.max(sample.abs()))
    }

    fn assert_clean(samples: &[f32], name: &str) {
        let peak = peak(samples);
        assert!(peak > 0.1, "{name} is too quiet: {peak}");
        assert!(peak <= 1.0, "{name} is clipping: {peak}");
        assert!(samples[0].abs() < 0.02, "{name} starts with a click");
        assert!(
            samples[samples.len() - 1].abs() < 0.02,
            "{name} ends with a click"
        );
    }

    #[test]
    fn effects_are_short_and_clean() {
        for effect in EFFECTS {
            let samples = render_effect(effect);
            assert_clean(&samples, &format!("{effect:?}"));
            assert!(samples.len() <= sample_count(LAUNCH_END.as_secs_f32()));
        }
    }

    #[test]
    fn music_loops_without_a_gap_or_a_click() {
        let samples = render_music();
        assert_eq!(samples.len(), sample_count(40.0));

        let loudest = peak(&samples);
        assert!((0.1..=1.0).contains(&loudest), "{loudest}");

        let beat = sample_count(2.0 * EIGHTH_SECONDS);
        assert!(peak(&samples[..beat]) > 0.1);
        assert!(peak(&samples[samples.len() - beat..]) > 0.05);

        let largest_step = samples
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0, f32::max);
        let seam = (samples[0] - samples[samples.len() - 1]).abs();
        assert!(seam <= largest_step, "{seam} {largest_step}");
    }

    #[test]
    fn tracks_have_the_same_length_and_valid_notes() {
        for track in [LEAD, BASS, HARMONY] {
            for bar in track
                .lines()
                .flat_map(|line| line.split('|'))
                .filter(|bar| !bar.trim().is_empty())
            {
                assert_eq!(bar.split_whitespace().count(), EIGHTHS_PER_BAR, "{bar}");
            }
            assert_eq!(track.matches('|').count(), 8);
            for token in track.split_whitespace() {
                assert!(
                    ["|", "-", "."].contains(&token) || note_frequency(token).is_some(),
                    "{token}"
                );
            }
        }
    }

    #[test]
    fn held_notes_are_merged() {
        let notes = parse_track("A4 - . - | A5");
        assert_eq!(notes.len(), 2);
        assert_eq!((notes[0].start, notes[0].length), (0, 2));
        assert_eq!((notes[1].start, notes[1].length), (4, 1));
        assert!((notes[0].frequency - 440.0).abs() < 0.01);
        assert!((notes[1].frequency - 880.0).abs() < 0.01);
    }

    #[test]
    fn looped_samples_restart_from_the_beginning() {
        let samples: Vec<f32> = LoopedSamples::new(vec![0.1, 0.2, 0.3]).take(5).collect();
        assert_eq!(samples, [0.1, 0.2, 0.3, 0.1, 0.2]);
        assert_eq!(LoopedSamples::new(Vec::new()).next(), None);
    }

    #[test]
    fn fades_stop_exactly_on_the_target() {
        assert_eq!(step_towards(0.0, 1.0, 0.4), 0.4);
        assert_eq!(step_towards(0.8, 1.0, 0.4), 1.0);
        assert_eq!(step_towards(0.3, 0.0, 0.4), 0.0);
    }
}
