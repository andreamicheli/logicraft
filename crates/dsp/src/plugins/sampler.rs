//! Sampler: plays recorded audio across the keyboard, 32 voices.
//!
//! One sample can be played three ways: while the key is held (looped if wanted), as a one-shot,
//! or cut into slices that sit on consecutive keys. Or zones map several samples over keys and
//! velocities ([`program`]). Each voice reads with 4-point cubic interpolation, which also
//! converts the sample's own rate to the host's, and has an amp envelope, a multimode filter
//! with its own envelope, two LFOs, pitch bend and glide. The host hands the audio over with
//! [`Plugin::set_sample`]; without it the Sampler is silent.

mod modulation;
pub mod program;

use std::sync::Arc;

use modulation::{FILTERS, FilterCoeffs, LFO_SHAPES, LFO_SYNCS, Svf, lfo_value, sync_quarters};
pub use program::{LoopMode, ProgramZone, SampleProgram};

use super::synth::{Adsr, AdsrRates, Event, EventKind, EventQueue, MAX_EVENTS, Stage};
use crate::params::{Params, choice, lin, log, param_plumbing, toggle};
use crate::util::{Smoother, frames_in, ms_to_samples, sane_channels, sane_sr};
use crate::{Category, ParamInfo, Plugin, PluginInfo, SampleSource, Transport, Unit, db_to_gain};

const PLAY_MODES: &[&str] = &["Classic", "One Shot", "Slice"];
const LOOP_MODES: &[&str] = &["Off", "Forward", "Ping-Pong"];
const VOICE_MODES: &[&str] = &["Poly", "Mono", "Legato"];

/// Parameter indices, in the order of [`SAMPLER_PARAMS`]. Saved sessions store ids, not indices.
const ROOT: usize = 0;
const TRANSPOSE: usize = 1;
const FINE: usize = 2;
const KEY_TRACK: usize = 3;
const KEY_LOW: usize = 4;
const KEY_HIGH: usize = 5;
const VEL_LOW: usize = 6;
const VEL_HIGH: usize = 7;
const VEL_SENS: usize = 8;
const ATTACK: usize = 9;
const DECAY: usize = 10;
const SUSTAIN: usize = 11;
const RELEASE: usize = 12;
const PLAY_MODE: usize = 13;
const START: usize = 14;
const LOOP_MODE: usize = 15;
const LOOP_START: usize = 16;
const LOOP_END: usize = 17;
const LEVEL: usize = 18;
const END: usize = 19;
const CROSSFADE: usize = 20;
const REVERSE: usize = 21;
const PAN: usize = 22;
const VOICE_MODE: usize = 23;
const GLIDE: usize = 24;
const BEND_RANGE: usize = 25;
const FILTER_TYPE: usize = 26;
const CUTOFF: usize = 27;
const RESONANCE: usize = 28;
const FILTER_ENV: usize = 29;
const FILTER_KEY: usize = 30;
const FILTER_VEL: usize = 31;
const F_ATTACK: usize = 32;
const F_DECAY: usize = 33;
const F_SUSTAIN: usize = 34;
const F_RELEASE: usize = 35;
/// First parameter of each LFO; the offsets below follow it.
const LFO: [usize; 2] = [36, 44];
const L_SHAPE: usize = 0;
const L_RATE: usize = 1;
const L_SYNC: usize = 2;
const L_RETRIG: usize = 3;
const L_PITCH: usize = 4;
const L_CUTOFF: usize = 5;
const L_AMP: usize = 6;
const L_PAN: usize = 7;
const SLICE_ROOT: usize = 52;
const SLICE_GATE: usize = 53;

static SAMPLER_PARAMS: [ParamInfo; 54] = [
    lin("root_note", "Root Note", 0.0, 127.0, 60.0, Unit::None),
    lin("transpose", "Transpose", -48.0, 48.0, 0.0, Unit::Semitones),
    lin("fine_tune", "Fine Tune", -100.0, 100.0, 0.0, Unit::Cents),
    toggle("key_track", "Key Tracking", true),
    lin("key_low", "Lowest Key", 0.0, 127.0, 0.0, Unit::None),
    lin("key_high", "Highest Key", 0.0, 127.0, 127.0, Unit::None),
    lin("vel_low", "Lowest Velocity", 1.0, 127.0, 1.0, Unit::None),
    lin("vel_high", "Highest Velocity", 1.0, 127.0, 127.0, Unit::None),
    lin("velocity", "Velocity Sens", 0.0, 100.0, 70.0, Unit::Percent),
    log("attack", "Attack", 0.1, 5000.0, 1.0, Unit::Ms),
    log("decay", "Decay", 1.0, 10000.0, 300.0, Unit::Ms),
    lin("sustain", "Sustain", 0.0, 100.0, 100.0, Unit::Percent),
    log("release", "Release", 1.0, 10000.0, 150.0, Unit::Ms),
    choice("play_mode", "Play Mode", PLAY_MODES, 0),
    lin("start", "Sample Start", 0.0, 100.0, 0.0, Unit::Percent),
    choice("loop_mode", "Loop", LOOP_MODES, 0),
    lin("loop_start", "Loop Start", 0.0, 100.0, 0.0, Unit::Percent),
    lin("loop_end", "Loop End", 0.0, 100.0, 100.0, Unit::Percent),
    lin("level", "Level", -48.0, 12.0, 0.0, Unit::Db),
    lin("end", "Sample End", 0.0, 100.0, 100.0, Unit::Percent),
    lin("crossfade", "Loop Crossfade", 0.0, 500.0, 0.0, Unit::Ms),
    toggle("reverse", "Reverse", false),
    lin("pan", "Pan", -100.0, 100.0, 0.0, Unit::Percent),
    choice("voice_mode", "Voices", VOICE_MODES, 0),
    lin("glide", "Glide", 0.0, 2000.0, 0.0, Unit::Ms),
    lin("bend_range", "Bend Range", 0.0, 24.0, 2.0, Unit::Semitones),
    choice("filter_type", "Filter", FILTERS, 0),
    log("cutoff", "Cutoff", 20.0, 20000.0, 20000.0, Unit::Hz),
    lin("resonance", "Resonance", 0.0, 100.0, 0.0, Unit::Percent),
    lin("filter_env", "Filter Env", -100.0, 100.0, 0.0, Unit::Percent),
    lin("filter_key", "Filter Key Tracking", 0.0, 100.0, 0.0, Unit::Percent),
    lin("filter_vel", "Filter Velocity", 0.0, 100.0, 0.0, Unit::Percent),
    log("filter_attack", "Filter Attack", 0.5, 5000.0, 1.0, Unit::Ms),
    log("filter_decay", "Filter Decay", 1.0, 10000.0, 300.0, Unit::Ms),
    lin("filter_sustain", "Filter Sustain", 0.0, 100.0, 0.0, Unit::Percent),
    log("filter_release", "Filter Release", 1.0, 10000.0, 200.0, Unit::Ms),
    choice("lfo1_shape", "LFO 1 Shape", LFO_SHAPES, 0),
    log("lfo1_rate", "LFO 1 Rate", 0.02, 40.0, 4.0, Unit::Hz),
    choice("lfo1_sync", "LFO 1 Sync", LFO_SYNCS, 0),
    toggle("lfo1_retrigger", "LFO 1 Retrigger", true),
    lin("lfo1_pitch", "LFO 1 to Pitch", -24.0, 24.0, 0.0, Unit::Semitones),
    lin("lfo1_cutoff", "LFO 1 to Cutoff", -100.0, 100.0, 0.0, Unit::Percent),
    lin("lfo1_amp", "LFO 1 to Volume", 0.0, 100.0, 0.0, Unit::Percent),
    lin("lfo1_pan", "LFO 1 to Pan", -100.0, 100.0, 0.0, Unit::Percent),
    choice("lfo2_shape", "LFO 2 Shape", LFO_SHAPES, 0),
    log("lfo2_rate", "LFO 2 Rate", 0.02, 40.0, 0.5, Unit::Hz),
    choice("lfo2_sync", "LFO 2 Sync", LFO_SYNCS, 0),
    toggle("lfo2_retrigger", "LFO 2 Retrigger", true),
    lin("lfo2_pitch", "LFO 2 to Pitch", -24.0, 24.0, 0.0, Unit::Semitones),
    lin("lfo2_cutoff", "LFO 2 to Cutoff", -100.0, 100.0, 0.0, Unit::Percent),
    lin("lfo2_amp", "LFO 2 to Volume", 0.0, 100.0, 0.0, Unit::Percent),
    lin("lfo2_pan", "LFO 2 to Pan", -100.0, 100.0, 0.0, Unit::Percent),
    lin("slice_root", "First Slice Key", 0.0, 127.0, 36.0, Unit::None),
    toggle("slice_gate", "Gated Slices", true),
];

pub static SAMPLER_INFO: PluginInfo = PluginInfo {
    id: "sampler",
    name: "Sampler",
    short_name: "Sampler",
    category: Category::Instrument,
    params: &SAMPLER_PARAMS,
    is_instrument: true,
    audiosuite: false,
};

const VOICES: usize = 32;
/// Fastest playback step in sample frames per output frame (keeps hostile pitch bounded).
const MAX_STEP: f64 = 256.0;
/// Samples between two updates of a voice's pitch, filter and LFOs.
const CONTROL: u32 = 16;
/// The zone index of a voice that plays the sample itself.
const MAIN: u16 = u16::MAX;
/// How long a choked, stolen or cut-off voice takes to go silent.
const CHOKE_MS: f32 = 4.0;
/// How much of the end of a slice (or of a sample with its end moved in) fades out.
const CUT_FADE_MS: f32 = 2.0;
const HELD: usize = 24;

#[derive(Debug, Clone, Copy)]
struct Voice {
    note: u8,
    /// Key still down (never for one-shots).
    held: bool,
    /// Released while the sustain pedal was down.
    sustained: bool,
    gain: f32,
    vel: f32,
    /// Read position in frames of the sample, mirrored when reversed.
    pos: f64,
    /// Frames per output frame at the note's pitch, before bend, glide and LFOs.
    base_step: f64,
    step: f64,
    forward: bool,
    looping: bool,
    env: Adsr,
    /// [`MAIN`] or the zone.
    zone: u16,
    reverse: bool,
    choke: u8,
    mode: LoopMode,
    /// Where the voice ends, and the loop, all in the voice's (mirrored) frames.
    end: f64,
    loop_a: f64,
    loop_b: f64,
    xfade: f64,
    /// Frames before `end` over which it fades out; 0 when the sample ends by itself.
    cut: f64,
    pan: f32,
    fenv: Adsr,
    svf: [[Svf; 2]; 2],
    /// Semitones still to glide.
    glide: f32,
    /// Semitones per sample towards 0.
    glide_rate: f32,
    /// Samples since the note began.
    age: u32,
    coeffs: FilterCoeffs,
    left: f32,
    right: f32,
    left_to: f32,
    right_to: f32,
    /// 1 until the voice is cut off; then falls to 0.
    fade: f32,
    fading: bool,
    /// Order of starting, for stealing.
    serial: u32,
}

impl Voice {
    fn new() -> Self {
        Self {
            note: 0,
            held: false,
            sustained: false,
            gain: 0.0,
            vel: 0.0,
            pos: 0.0,
            base_step: 1.0,
            step: 1.0,
            forward: true,
            looping: false,
            env: Adsr::new(),
            zone: MAIN,
            reverse: false,
            choke: 0,
            mode: LoopMode::Off,
            end: 0.0,
            loop_a: 0.0,
            loop_b: 0.0,
            xfade: 0.0,
            cut: 0.0,
            pan: 0.0,
            fenv: Adsr::new(),
            svf: [[Svf::default(); 2]; 2],
            glide: 0.0,
            glide_rate: 0.0,
            age: 0,
            coeffs: FilterCoeffs::default(),
            left: 1.0,
            right: 1.0,
            left_to: 1.0,
            right_to: 1.0,
            fade: 1.0,
            fading: false,
            serial: 0,
        }
    }

    fn active(&self) -> bool {
        self.env.stage != Stage::Idle
    }

    fn stop(&mut self) {
        *self = Voice::new();
    }

    fn release(&mut self) {
        self.held = false;
        self.sustained = false;
        self.env.gate_off();
        self.fenv.gate_off();
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct LfoSet {
    shape: usize,
    rate: f64,
    sync: usize,
    retrigger: bool,
    pitch: f32,
    cutoff: f32,
    amp: f32,
    pan: f32,
}

impl LfoSet {
    fn used(&self) -> bool {
        self.pitch != 0.0 || self.cutoff != 0.0 || self.amp != 0.0 || self.pan != 0.0
    }
}

/// Values derived from the parameters (refreshed on every change).
#[derive(Debug, Clone, Copy)]
struct Derived {
    root: f64,
    /// Transpose plus fine tune, in semitones.
    offset: f64,
    key_track: bool,
    keys: (u8, u8),
    vels: (u8, u8),
    sens: f32,
    mode: usize,
    start: f64,
    end: f64,
    loop_mode: LoopMode,
    /// Loop start and end as fractions of the sample (start <= end).
    loop_span: (f64, f64),
    crossfade_ms: f32,
    reverse: bool,
    pan: f32,
    voice_mode: usize,
    glide_ms: f32,
    bend_range: f32,
    filter: usize,
    cutoff: f32,
    resonance: f32,
    filter_env: f32,
    filter_key: f32,
    filter_vel: f32,
    lfo: [LfoSet; 2],
    slice_root: u8,
    slice_gate: bool,
}

/// A MIDI key or velocity parameter as a whole number in `lo..=127`.
fn whole(v: f32, lo: u8) -> u8 {
    if v.is_finite() { v.round().clamp(f32::from(lo), 127.0) as u8 } else { lo }
}

fn ordered(a: u8, b: u8) -> (u8, u8) {
    (a.min(b), a.max(b))
}

fn unit(x: f32) -> f64 {
    if x.is_finite() { f64::from(x).clamp(0.0, 1.0) } else { 0.0 }
}

/// 4-point cubic (Catmull-Rom) interpolation of `x` at fractional frame `pos` (>= 0). Reads
/// outside the slice are silence.
#[inline]
fn hermite(x: &[f32], pos: f64) -> f32 {
    let i = pos as usize;
    let t = (pos - i as f64) as f32;
    let at = |k: usize| x.get(k).copied().unwrap_or(0.0);
    let x0 = at(i);
    if t == 0.0 {
        return if x0.is_finite() { x0 } else { 0.0 };
    }
    let xm1 = at(i.saturating_sub(1));
    let x1 = at(i.saturating_add(1));
    let x2 = at(i.saturating_add(2));
    let c1 = 0.5 * (x1 - xm1);
    let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
    let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
    let y = ((c3 * t + c2) * t + c1) * t + x0;
    // A float file can hold NaN or infinities; they play as silence.
    if y.is_finite() { y } else { 0.0 }
}

/// What a note is to play: where in which audio, and how.
struct Start {
    zone: u16,
    semis: f64,
    sample_sr: f32,
    len: usize,
    start: f64,
    end: f64,
    loop_mode: LoopMode,
    loop_span: (f64, f64),
    crossfade_ms: f32,
    reverse: bool,
    one_shot: bool,
    choke: u8,
    gain: f32,
    pan: f32,
}

/// Plays recorded audio across the keyboard.
pub struct Sampler {
    p: Params,
    d: Derived,
    sr: f32,
    ch: usize,
    sample: Option<Arc<dyn SampleSource>>,
    /// Frames in the sample (0 = nothing to play).
    len: usize,
    /// The sample's own rate.
    sample_sr: f32,
    /// Frames of the longest zone.
    longest_zone: f32,
    voices: [Voice; VOICES],
    events: EventQueue,
    rates: AdsrRates,
    filter_rates: AdsrRates,
    level: Smoother,
    /// Samples counted for free-running LFOs, set from the transport while it plays.
    clock: u64,
    tempo: f64,
    bend: f32,
    pedal: bool,
    /// Keys down in mono and legato, oldest first.
    held: [(u8, u8); HELD],
    held_len: usize,
    last_note: Option<u8>,
    serial: u32,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

/// A usable sample rate: the host's when the file's is not.
fn rate_of(sample: &dyn SampleSource, host: f32) -> f32 {
    let rate = sample.sample_rate();
    if rate.is_finite() && rate > 0.0 { rate.min(1_536_000.0) } else { host }
}

fn frames_of(sample: &dyn SampleSource) -> usize {
    if sample.num_channels() == 0 { 0 } else { sample.frames() }
}

impl Sampler {
    pub fn new() -> Self {
        let mut s = Self {
            p: Params::new(&SAMPLER_PARAMS),
            d: Derived {
                root: 60.0,
                offset: 0.0,
                key_track: true,
                keys: (0, 127),
                vels: (1, 127),
                sens: 0.7,
                mode: 0,
                start: 0.0,
                end: 1.0,
                loop_mode: LoopMode::Off,
                loop_span: (0.0, 1.0),
                crossfade_ms: 0.0,
                reverse: false,
                pan: 0.0,
                voice_mode: 0,
                glide_ms: 0.0,
                bend_range: 2.0,
                filter: 0,
                cutoff: 20_000.0,
                resonance: 0.0,
                filter_env: 0.0,
                filter_key: 0.0,
                filter_vel: 0.0,
                lfo: [LfoSet::default(); 2],
                slice_root: 36,
                slice_gate: true,
            },
            sr: 48_000.0,
            ch: 0,
            sample: None,
            len: 0,
            sample_sr: 48_000.0,
            longest_zone: 0.0,
            voices: [Voice::new(); VOICES],
            events: EventQueue::new(),
            rates: AdsrRates::default(),
            filter_rates: AdsrRates::default(),
            level: Smoother::new(1.0),
            clock: 0,
            tempo: 120.0,
            bend: 0.0,
            pedal: false,
            held: [(0, 0); HELD],
            held_len: 0,
            last_note: None,
            serial: 0,
        };
        s.update();
        s
    }

    fn update(&mut self) {
        let v = |i| self.p.v(i);
        let pct = |i| f64::from(v(i) / 100.0).clamp(0.0, 1.0);
        let (ls, le) = (pct(LOOP_START), pct(LOOP_END));
        let (a, b) = (pct(START), pct(END));
        let lfo = |at: usize| LfoSet {
            shape: self.p.choice(at + L_SHAPE),
            rate: f64::from(v(at + L_RATE)),
            sync: self.p.choice(at + L_SYNC),
            retrigger: self.p.on(at + L_RETRIG),
            pitch: v(at + L_PITCH),
            cutoff: v(at + L_CUTOFF) / 100.0,
            amp: v(at + L_AMP) / 100.0,
            pan: v(at + L_PAN) / 100.0,
        };
        let loop_mode = match self.p.choice(LOOP_MODE) {
            1 => LoopMode::Forward,
            2 => LoopMode::PingPong,
            _ => LoopMode::Off,
        };
        self.d = Derived {
            root: f64::from(whole(v(ROOT), 0)),
            offset: f64::from(v(TRANSPOSE)) + f64::from(v(FINE)) / 100.0,
            key_track: self.p.on(KEY_TRACK),
            keys: ordered(whole(v(KEY_LOW), 0), whole(v(KEY_HIGH), 0)),
            vels: ordered(whole(v(VEL_LOW), 1), whole(v(VEL_HIGH), 1)),
            sens: (v(VEL_SENS) / 100.0).clamp(0.0, 1.0),
            mode: self.p.choice(PLAY_MODE),
            start: a.min(b),
            end: a.max(b),
            loop_mode,
            loop_span: (ls.min(le), ls.max(le)),
            crossfade_ms: v(CROSSFADE),
            reverse: self.p.on(REVERSE),
            pan: v(PAN) / 100.0,
            voice_mode: self.p.choice(VOICE_MODE),
            glide_ms: v(GLIDE),
            bend_range: v(BEND_RANGE),
            filter: self.p.choice(FILTER_TYPE).min(FILTERS.len() - 1),
            cutoff: v(CUTOFF),
            resonance: v(RESONANCE) / 100.0,
            filter_env: v(FILTER_ENV) / 100.0,
            filter_key: v(FILTER_KEY) / 100.0,
            filter_vel: v(FILTER_VEL) / 100.0,
            lfo: [lfo(LFO[0]), lfo(LFO[1])],
            slice_root: whole(v(SLICE_ROOT), 0),
            slice_gate: self.p.on(SLICE_GATE),
        };
        self.rates = AdsrRates::new(v(ATTACK), v(DECAY), v(SUSTAIN) / 100.0, v(RELEASE), self.sr);
        self.filter_rates = AdsrRates::new(v(F_ATTACK), v(F_DECAY), v(F_SUSTAIN) / 100.0, v(F_RELEASE), self.sr);
        self.level.set(db_to_gain(v(LEVEL)));
    }

    fn program(&self) -> Option<&SampleProgram> {
        self.sample.as_deref().and_then(SampleSource::program)
    }

    fn audio(&self, zone: u16) -> Option<&dyn SampleSource> {
        if zone == MAIN { self.sample.as_deref() } else { self.program()?.zones.get(usize::from(zone)).map(|z| &*z.sample) }
    }

    /// The sample itself for a note, as one of the three quick ways plays it.
    fn main_start(&self, note: u8, vel: u8) -> Option<Start> {
        let d = self.d;
        if self.len == 0 || note < d.keys.0 || note > d.keys.1 || vel < d.vels.0 || vel > d.vels.1 {
            return None;
        }
        let mut s = Start {
            zone: MAIN,
            semis: if d.key_track { f64::from(note) - d.root } else { 0.0 },
            sample_sr: self.sample_sr,
            len: self.len,
            start: d.start,
            end: d.end,
            loop_mode: d.loop_mode,
            loop_span: d.loop_span,
            crossfade_ms: d.crossfade_ms,
            reverse: d.reverse,
            one_shot: d.mode == 1,
            choke: 0,
            gain: 1.0,
            pan: 0.0,
        };
        if d.mode == 2 {
            // Slices: each plays at its own pitch, from its start to the next one.
            let slices = self.program().map_or(&[][..], |p| &p.slices);
            let i = usize::from(note.checked_sub(d.slice_root)?);
            if i >= slices.len().max(1) {
                return None;
            }
            let from = slices.get(i).map_or(0.0, |x| unit(*x));
            let to = slices.get(i + 1).map_or(1.0, |x| unit(*x));
            if to <= from {
                return None;
            }
            (s.semis, s.start, s.end) = (0.0, from, to);
            (s.loop_mode, s.one_shot) = (LoopMode::Off, !d.slice_gate);
        }
        Some(s)
    }

    fn zone_start(&self, index: usize, note: u8, vel: u8) -> Option<Start> {
        let z = self.program()?.zones.get(index)?;
        if note < z.keys.0 || note > z.keys.1 || vel < z.vels.0 || vel > z.vels.1 {
            return None;
        }
        let len = frames_of(&*z.sample);
        if len == 0 {
            return None;
        }
        let (a, b) = (unit(z.start), unit(z.end));
        let (la, lb) = (unit(z.loop_start), unit(z.loop_end));
        Some(Start {
            zone: u16::try_from(index).ok().filter(|i| *i != MAIN)?,
            semis: if self.d.key_track { f64::from(note) - f64::from(z.root) } else { 0.0 } + f64::from(z.tune),
            sample_sr: rate_of(&*z.sample, self.sr),
            len,
            start: a.min(b),
            end: a.max(b),
            loop_mode: z.loop_mode,
            loop_span: (la.min(lb), la.max(lb)),
            crossfade_ms: z.crossfade_ms,
            reverse: z.reverse,
            one_shot: z.one_shot || self.d.mode == 1,
            choke: z.choke,
            gain: if z.gain.is_finite() { z.gain.clamp(0.0, 16.0) } else { 0.0 },
            pan: if z.pan.is_finite() { z.pan.clamp(-1.0, 1.0) } else { 0.0 },
        })
    }

    /// A free voice, else the quietest released one, else the oldest.
    fn free_voice(&self) -> usize {
        self.voices.iter().position(|v| !v.active()).unwrap_or_else(|| {
            self.voices
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    let key = |v: &Voice| (v.held, !v.fading, if v.held { v.serial as f32 } else { v.env.level });
                    key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal)
                })
                .map_or(0, |(i, _)| i)
        })
    }

    fn begin(&mut self, s: &Start, note: u8, vel: u8, from: Option<u8>) {
        let d = self.d;
        let semis = s.semis + d.offset;
        let step = f64::from(s.sample_sr) / f64::from(self.sr) * 2f64.powf(semis / 12.0);
        if !step.is_finite() || step <= 0.0 {
            return;
        }
        let len = s.len as f64;
        let last = s.len.saturating_sub(1) as f64;
        // Reversed playback reads the sample mirrored, so everything else stays as forwards.
        let mirror = |a: f64, b: f64| if s.reverse { (1.0 - b, 1.0 - a) } else { (a, b) };
        let (start, end) = mirror(s.start, s.end);
        let (start, end) = (start * last, end * len);
        let (la, lb) = mirror(s.loop_span.0, s.loop_span.1);
        let (la, lb) = (la * len, (lb * len).min(end));
        let looping = !s.one_shot && s.loop_mode != LoopMode::Off && lb - la >= 1.0 && start < lb;
        let xfade = if looping && s.loop_mode == LoopMode::Forward {
            let frames = f64::from(ms_to_samples(s.crossfade_ms, s.sample_sr));
            frames.min(la).min(lb - la).max(0.0)
        } else {
            0.0
        };
        let cut = if end < len - 0.5 { f64::from(ms_to_samples(CUT_FADE_MS, s.sample_sr)).min((end - start) * 0.5) } else { 0.0 };
        let gain = s.gain * ((1.0 - d.sens) + d.sens * f32::from(vel) / 127.0);
        let glide_samples = ms_to_samples(d.glide_ms, self.sr);
        let glide = match from {
            Some(f) if glide_samples >= 1.0 && d.key_track => f32::from(f) - f32::from(note),
            _ => 0.0,
        };
        let idx = self.free_voice();
        self.serial = self.serial.wrapping_add(1);
        let serial = self.serial;
        if let Some(v) = self.voices.get_mut(idx) {
            *v = Voice {
                note,
                held: !s.one_shot,
                gain,
                vel: f32::from(vel) / 127.0,
                pos: start,
                base_step: step.min(MAX_STEP),
                step: step.min(MAX_STEP),
                looping,
                zone: s.zone,
                reverse: s.reverse,
                choke: s.choke,
                mode: s.loop_mode,
                end,
                loop_a: la,
                loop_b: lb,
                xfade,
                cut,
                pan: s.pan,
                glide,
                glide_rate: if glide == 0.0 { 0.0 } else { glide.abs() / glide_samples },
                serial,
                ..Voice::new()
            };
            v.env.gate_on();
            v.fenv.gate_on();
        }
    }

    /// Starts the voices `note` calls for: every zone over it, or the sample. False when none.
    fn strike(&mut self, note: u8, vel: u8, from: Option<u8>) -> bool {
        let zones = if self.d.mode == 2 { 0 } else { self.program().map_or(0, |p| p.zones.len()) };
        if zones == 0 {
            let Some(s) = self.main_start(note, vel) else { return false };
            self.begin(&s, note, vel, from);
            return true;
        }
        // Cut the choked groups before starting, so layers of one note don't cut each other.
        for i in 0..zones {
            if let Some(group) = self.zone_start(i, note, vel).map(|s| s.choke).filter(|g| *g != 0) {
                self.voices.iter_mut().filter(|v| v.active() && v.choke == group && v.serial <= self.serial).for_each(|v| v.fading = true);
            }
        }
        let mut any = false;
        for i in 0..zones {
            if let Some(s) = self.zone_start(i, note, vel) {
                self.begin(&s, note, vel, from);
                any = true;
            }
        }
        any
    }

    fn hold(&mut self, note: u8, vel: u8) {
        self.unhold(note);
        if self.held_len == HELD {
            self.held.copy_within(1.., 0);
            self.held_len -= 1;
        }
        if let Some(slot) = self.held.get_mut(self.held_len) {
            *slot = (note, vel);
            self.held_len += 1;
        }
    }

    fn unhold(&mut self, note: u8) {
        if let Some(i) = self.held.iter().take(self.held_len).position(|h| h.0 == note) {
            self.held.copy_within(i + 1..self.held_len, i);
            self.held_len -= 1;
        }
    }

    /// Legato: the sounding voices move to `note` without starting over. False when none sounds.
    fn slur(&mut self, note: u8) -> bool {
        let d = self.d;
        let glide_samples = ms_to_samples(d.glide_ms, self.sr);
        let mut any = false;
        for v in self.voices.iter_mut().filter(|v| v.held && !v.fading) {
            let by = f64::from(note) - f64::from(v.note);
            if d.key_track && d.mode != 2 {
                v.base_step = (v.base_step * 2f64.powf(by / 12.0)).min(MAX_STEP);
                if glide_samples >= 1.0 {
                    v.glide -= by as f32;
                    v.glide_rate = v.glide.abs() / glide_samples;
                }
                // Take the new pitch from the next sample, not the next control tick.
                v.step = (v.base_step * 2f64.powf(f64::from(v.glide + self.bend * d.bend_range) / 12.0)).min(MAX_STEP);
            }
            v.note = note;
            any = true;
        }
        any
    }

    fn start_note(&mut self, note: u8, vel: u8) {
        if vel == 0 {
            self.stop_note(note);
            return;
        }
        let (note, vel) = (note.min(127), vel.min(127));
        let mode = self.d.voice_mode;
        if mode == 0 {
            // Retriggering a held key releases the earlier voice instead of stacking it.
            self.stop_note(note);
            if self.d.mode == 2 {
                self.voices.iter_mut().filter(|v| v.note == note && v.active()).for_each(|v| v.fading = true);
            }
            let from = self.last_note;
            if self.strike(note, vel, from) {
                self.last_note = Some(note);
            }
            return;
        }
        let legato = mode == 2 && self.held_len > 0;
        self.hold(note, vel);
        if legato && self.d.mode != 2 && self.slur(note) {
            self.last_note = Some(note);
            return;
        }
        for v in self.voices.iter_mut().filter(|v| v.active()) {
            v.held = false;
            v.fading = true;
        }
        let from = self.last_note;
        if self.strike(note, vel, from) {
            self.last_note = Some(note);
        }
    }

    fn stop_note(&mut self, note: u8) {
        if self.d.voice_mode != 0 {
            let top = self.held_len.checked_sub(1).and_then(|i| self.held.get(i)).map(|h| h.0);
            self.unhold(note);
            // Back to the key held before, when the one that sounds comes up.
            if top == Some(note)
                && let Some(&(back, vel)) = self.held_len.checked_sub(1).and_then(|i| self.held.get(i))
            {
                if !(self.d.mode != 2 && self.d.voice_mode == 2 && self.slur(back)) {
                    for v in self.voices.iter_mut().filter(|v| v.active()) {
                        v.held = false;
                        v.fading = true;
                    }
                    let from = self.last_note;
                    self.strike(back, vel, from);
                }
                self.last_note = Some(back);
                return;
            }
        }
        for v in self.voices.iter_mut().filter(|v| v.held && v.note == note) {
            if self.pedal {
                v.held = false;
                v.sustained = true;
            } else {
                v.release();
            }
        }
    }

    fn apply(&mut self, kind: EventKind) {
        match kind {
            EventKind::On(n, v) => self.start_note(n, v),
            EventKind::Off(n) => self.stop_note(n),
            EventKind::AllOff => {
                self.held_len = 0;
                self.pedal = false;
                for v in &mut self.voices {
                    v.release();
                }
            }
            EventKind::Sustain(down) => {
                self.pedal = down;
                if !down {
                    self.voices.iter_mut().filter(|v| v.sustained).for_each(Voice::release);
                }
            }
            // As a fraction of the bend range, -1 to 1.
            EventKind::Bend(x) => self.bend = x,
            EventKind::ResetControllers => {
                self.bend = 0.0;
                self.apply(EventKind::Sustain(false));
            }
        }
    }

    /// Works out a voice's pitch, filter and volumes for the next [`CONTROL`] samples.
    #[inline]
    fn control(&self, v: &mut Voice) {
        let d = &self.d;
        let (mut pitch, mut cutoff, mut amp, mut pan) = (v.glide + self.bend * d.bend_range, 0.0, 1.0, d.pan + v.pan);
        for (i, l) in d.lfo.iter().enumerate() {
            if !l.used() {
                continue;
            }
            let samples = if l.retrigger { u64::from(v.age) } else { self.clock };
            let seconds = samples as f64 / f64::from(self.sr);
            let cycles = match sync_quarters(l.sync) {
                Some(q) => seconds * self.tempo / 60.0 / q,
                None => seconds * l.rate,
            };
            let seed = i as u32 + if l.retrigger { v.serial.wrapping_mul(2) } else { 0 };
            let x = lfo_value(l.shape, cycles, seed);
            pitch += x * l.pitch;
            cutoff += x * l.cutoff * 5.0;
            amp *= 1.0 - l.amp * 0.5 * (1.0 - x);
            pan += x * l.pan;
        }
        v.step = if pitch == 0.0 { v.base_step } else { (v.base_step * 2f64.powf(f64::from(pitch) / 12.0)).min(MAX_STEP) };
        let pan = pan.clamp(-1.0, 1.0);
        v.left_to = amp * (1.0 - pan.max(0.0));
        v.right_to = amp * (1.0 + pan.min(0.0));
        if v.age == 0 {
            (v.left, v.right) = (v.left_to, v.right_to);
        }
        if d.filter != 0 {
            let octaves =
                cutoff + v.fenv.level * d.filter_env * 8.0 + (f32::from(v.note) - 60.0) / 12.0 * d.filter_key + (v.vel - 1.0) * d.filter_vel * 4.0;
            v.coeffs = FilterCoeffs::new(d.cutoff * 2f32.powf(octaves), d.resonance, self.sr);
        }
    }

    /// Adds every voice's output for frame `n` into `io` and advances the voices.
    #[inline]
    fn render_frame(&mut self, io: &mut [Vec<f32>], ch: usize, n: usize, level: f32) {
        let fade_step = 1.0 / ms_to_samples(CHOKE_MS, self.sr).max(1.0);
        let filter = self.d.filter;
        let stages = if filter == 2 || filter == 4 { 2 } else { 1 };
        for i in 0..VOICES {
            let Some(&voice) = self.voices.get(i) else { break };
            let mut v = voice;
            if !v.active() {
                continue;
            }
            if v.age % CONTROL == 0 {
                self.control(&mut v);
            }
            let env = v.env.next(&self.rates);
            v.fenv.next(&self.filter_rates);
            let Some(sample) = self.audio(v.zone) else {
                v.stop();
                if let Some(slot) = self.voices.get_mut(i) {
                    *slot = v;
                }
                continue;
            };
            let nch = sample.num_channels();
            let len = frames_of(sample);
            // Smoothed over about a millisecond, so a square LFO doesn't click.
            v.left += (v.left_to - v.left) * 0.05;
            v.right += (v.right_to - v.right) * 0.05;
            let mut a = env * v.gain * level * v.fade;
            if v.cut > 0.0 && v.end - v.pos < v.cut {
                a *= ((v.end - v.pos) / v.cut).clamp(0.0, 1.0) as f32;
            }
            let last = len.saturating_sub(1) as f64;
            let at = |pos: f64| if v.reverse { (last - pos).max(0.0) } else { pos };
            // Near the end of a crossfaded loop, the audio before the loop start fades in.
            let into = if v.looping && v.xfade > 0.0 { ((v.pos - (v.loop_b - v.xfade)) / v.xfade).clamp(0.0, 1.0) } else { 0.0 };
            for (c, b) in io.iter_mut().take(ch).enumerate() {
                let src = if nch == 1 { 0 } else { c };
                if let (Some(out), Some(data)) = (b.get_mut(n), sample.channel(src)) {
                    let mut x = hermite(data, at(v.pos));
                    if into > 0.0 {
                        let other = hermite(data, at(v.pos - (v.loop_b - v.loop_a)));
                        x += (other - x) * into as f32;
                    }
                    if filter != 0
                        && let Some(chain) = v.svf.get_mut(c)
                    {
                        for stage in chain.iter_mut().take(stages) {
                            x = stage.run(x, v.coeffs, filter);
                        }
                    }
                    let side = match (ch, c) {
                        (1, _) => 1.0,
                        (_, 0) => v.left,
                        (_, 1) => v.right,
                        _ => 1.0,
                    };
                    *out += x * a * side;
                }
            }
            let region = v.looping.then_some((v.loop_a, v.loop_b));
            v.age = v.age.wrapping_add(1);
            if v.glide != 0.0 {
                v.glide = if v.glide.abs() <= v.glide_rate { 0.0 } else { v.glide - v.glide_rate.copysign(v.glide) };
                if v.glide == 0.0 {
                    // Land on the note at once, not at the next control tick.
                    self.control(&mut v);
                }
            }
            if v.fading {
                v.fade -= fade_step;
            }
            let (end, mode) = (v.end, v.mode);
            advance(&mut v, end, region, mode);
            if v.fade <= 0.0 {
                v.stop();
            }
            if let Some(slot) = self.voices.get_mut(i) {
                *slot = v;
            }
        }
    }
}

/// Moves a voice's read position one output frame on, looping or ending it.
#[inline]
fn advance(v: &mut Voice, len: f64, region: Option<(f64, f64)>, mode: LoopMode) {
    let was_forward = v.forward;
    v.pos = if was_forward { v.pos + v.step } else { v.pos - v.step };
    match region {
        Some((ls, le)) if mode == LoopMode::PingPong => {
            // How far past the edge it was heading for, measured from the edge it left. A step of
            // more than the loop's width crosses it more than once: fold the distance into the
            // loop (even crossings keep the direction, odd ones turn it round) instead of
            // reflecting once and dropping the rest of the travel.
            let width = le - ls;
            let dist = if was_forward { v.pos - ls } else { le - v.pos };
            if width > 0.0 && dist >= width && dist.is_finite() {
                let crossings = (dist / width).floor();
                let into = dist - crossings * width;
                let odd = crossings % 2.0 == 1.0;
                (v.pos, v.forward) = match (was_forward, odd) {
                    (true, false) => (ls + into, true),
                    (true, true) => (le - into, false),
                    (false, false) => (le - into, false),
                    (false, true) => (ls + into, true),
                };
            }
        }
        Some((ls, le)) => {
            if v.pos >= le {
                v.pos = ls + (v.pos - ls) % (le - ls);
            }
        }
        None => {
            if v.pos >= len || !v.pos.is_finite() {
                v.stop();
            }
        }
    }
    if !v.pos.is_finite() || v.pos < 0.0 {
        v.stop();
    }
}

impl Plugin for Sampler {
    param_plumbing!(SAMPLER_INFO);

    fn prepare(&mut self, sample_rate: f32, _max_block: usize, channels: usize) {
        self.sr = sane_sr(sample_rate);
        self.ch = sane_channels(channels);
        self.level.set_time(20.0, self.sr);
        self.update();
        self.reset();
    }

    fn reset(&mut self) {
        for v in &mut self.voices {
            v.stop();
        }
        self.events.clear();
        self.level.snap();
        (self.clock, self.bend, self.pedal, self.held_len, self.last_note, self.serial) = (0, 0.0, false, 0, None, 0);
    }

    fn set_transport(&mut self, transport: &Transport) {
        if transport.tempo.is_finite() && transport.tempo > 0.0 {
            self.tempo = transport.tempo;
        }
        if transport.playing {
            self.clock = u64::try_from(transport.samples).unwrap_or(0);
        }
    }

    fn process(&mut self, io: &mut [Vec<f32>], frames: usize) {
        let ch = self.ch.min(io.len());
        let frames = frames_in(io, frames, ch);
        for b in io.iter_mut().take(ch) {
            b.iter_mut().take(frames).for_each(|x| *x = 0.0);
        }
        let mut evs = [Event { offset: 0, kind: EventKind::AllOff }; MAX_EVENTS];
        let count = self.events.take(frames, &mut evs);
        let mut next = 0;
        for n in 0..frames {
            while let Some(e) = evs.get(next).filter(|_| next < count) {
                if e.offset > n {
                    break;
                }
                let kind = e.kind;
                self.apply(kind);
                next += 1;
            }
            let level = self.level.next();
            self.render_frame(io, ch, n, level);
            self.clock = self.clock.wrapping_add(1);
        }
        // Events for an empty block take effect immediately.
        for e in evs.iter().take(count).skip(next) {
            self.apply(e.kind);
        }
    }

    fn tail_samples(&self) -> usize {
        let release = ms_to_samples(self.p.v(RELEASE), self.sr);
        // A one-shot keeps playing its sample after the note ends.
        let one_shot = self.d.mode == 1 || (self.d.mode == 2 && !self.d.slice_gate);
        let main = if one_shot { self.len as f32 * self.sr / self.sample_sr } else { 0.0 };
        let zones = self.program().is_some_and(|p| p.zones.iter().any(|z| z.one_shot)) || self.d.mode == 1;
        let rest = main.max(if zones { self.longest_zone } else { 0.0 });
        let t = release + rest;
        if t.is_finite() { t.min(1.0e9) as usize } else { 0 }
    }

    fn note_on(&mut self, offset: usize, note: u8, velocity: u8) {
        self.events.push(offset, EventKind::On(note, velocity));
    }

    fn note_off(&mut self, offset: usize, note: u8) {
        self.events.push(offset, EventKind::Off(note));
    }

    fn midi(&mut self, offset: usize, msg: [u8; 3]) {
        let [status, d1, d2] = msg;
        let kind = match (status & 0xF0, d1) {
            (0xB0, 64) => EventKind::Sustain(d2 >= 64),
            (0xB0, 120 | 123) => EventKind::AllOff,
            (0xB0, 121) => EventKind::ResetControllers,
            (0xE0, _) => {
                let v = (i32::from(d2 & 0x7F) << 7 | i32::from(d1 & 0x7F)) - 8192;
                EventKind::Bend(v as f32 / 8192.0)
            }
            _ => return,
        };
        self.events.push(offset, kind);
    }

    fn all_notes_off(&mut self) {
        self.events.push(0, EventKind::AllOff);
    }

    fn set_sample(&mut self, sample: Option<Arc<dyn SampleSource>>) -> bool {
        for v in &mut self.voices {
            v.stop();
        }
        self.held_len = 0;
        self.len = sample.as_deref().map_or(0, frames_of);
        // An unusable rate plays at the host rate rather than not at all.
        self.sample_sr = sample.as_deref().map_or(self.sr, |s| rate_of(s, self.sr));
        let zones = sample.as_deref().and_then(SampleSource::program).map_or(&[][..], |p| &p.zones);
        self.longest_zone = zones.iter().map(|z| frames_of(&*z.sample) as f32 * self.sr / rate_of(&*z.sample, self.sr)).fold(0.0, f32::max);
        self.sample = sample;
        true
    }
}

#[cfg(test)]
mod tests;
