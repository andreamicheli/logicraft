//! Auto Filter: a resonant low, band or high-pass whose cutoff is moved by the level of the signal (or of a side chain
//! key) and by an LFO that can keep to the song, with drive in front.
//!
//! The filter is a state-variable filter in its trapezoidal (zero-delay feedback) form, which stays stable while its
//! cutoff moves every few samples.

use std::f32::consts::{PI, TAU};

use crate::params::{Params, choice, lin, log, param_plumbing};
use crate::util::{Smoother, flush, frames_in, sane_channels, sane_sr, time_coef};
use crate::{Category, ParamInfo, Plugin, PluginInfo, Transport, Unit, db_to_gain};

const MODE_CHOICES: &[&str] = &["Low Pass", "Band Pass", "High Pass"];
const SHAPE_CHOICES: &[&str] = &["Sine", "Triangle", "Saw Up", "Saw Down", "Square"];
const SYNC_CHOICES: &[&str] = &["Free", "1/16", "1/8", "1/4", "1/2", "1 Bar", "2 Bars", "4 Bars"];
/// Quarter notes in a cycle of each synced choice (bars of four quarters).
const SYNC_QUARTERS: [f64; 8] = [0.0, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0];
/// Octaves the envelope and the LFO reach at full amount.
const ENV_OCTAVES: f32 = 6.0;
const LFO_OCTAVES: f32 = 4.0;
/// Samples between two coefficient updates.
const STEP: usize = 8;

static PARAMS: [ParamInfo; 13] = [
    choice("mode", "Mode", MODE_CHOICES, 0),
    log("cutoff", "Cutoff", 20.0, 20000.0, 800.0, Unit::Hz),
    lin("resonance", "Resonance", 0.0, 100.0, 35.0, Unit::Percent),
    lin("drive", "Drive", 0.0, 30.0, 0.0, Unit::Db),
    lin("env_amount", "Env Amount", -100.0, 100.0, 50.0, Unit::Percent),
    log("env_attack", "Env Attack", 0.1, 200.0, 8.0, Unit::Ms),
    log("env_release", "Env Release", 5.0, 2000.0, 160.0, Unit::Ms),
    lin("lfo_amount", "LFO Amount", 0.0, 100.0, 0.0, Unit::Percent),
    choice("lfo_shape", "LFO Shape", SHAPE_CHOICES, 0),
    choice("lfo_sync", "LFO Sync", SYNC_CHOICES, 5),
    log("lfo_rate", "LFO Rate", 0.02, 20.0, 1.0, Unit::Hz),
    lin("mix", "Mix", 0.0, 100.0, 100.0, Unit::Percent),
    lin("output", "Output", -24.0, 12.0, 0.0, Unit::Db),
];

pub static INFO: PluginInfo = PluginInfo {
    id: "auto_filter",
    name: "Auto Filter",
    short_name: "AutoFlt",
    category: Category::Eq,
    params: &PARAMS,
    is_instrument: false,
    audiosuite: true,
};

/// The LFO at `t` cycles, -1..=1.
fn wave(shape: usize, t: f64) -> f32 {
    let t = t.rem_euclid(1.0) as f32;
    match shape {
        1 => {
            if t < 0.5 {
                4.0 * t - 1.0
            } else {
                3.0 - 4.0 * t
            }
        }
        2 => 2.0 * t - 1.0,
        3 => 1.0 - 2.0 * t,
        4 => {
            if t < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        _ => (TAU * t).sin(),
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Svf {
    a: f32,
    b: f32,
}

impl Svf {
    /// One sample through the filter with `g` = tan(pi·f/sr) and damping `k`: (low, band, high).
    fn tick(&mut self, x: f32, g: f32, k: f32) -> (f32, f32, f32) {
        let high = (x - (k + g) * self.a - self.b) / (1.0 + g * (g + k));
        let band = g * high + self.a;
        let low = g * band + self.b;
        self.a = flush(g * high + band);
        self.b = flush(g * band + low);
        (low, band, high)
    }
}

pub struct AutoFilter {
    p: Params,
    sr: f32,
    filters: Vec<Svf>,
    env: f32,
    /// LFO phase in cycles while it runs on its own.
    phase: f64,
    transport: Transport,
    since_transport: u64,
    /// The filter's `g`, kept between coefficient updates.
    g: f32,
    mix: Smoother,
    output: Smoother,
}

impl Default for AutoFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoFilter {
    pub fn new() -> Self {
        let mut f = Self {
            p: Params::new(&PARAMS),
            sr: 48_000.0,
            filters: Vec::new(),
            env: 0.0,
            phase: 0.0,
            transport: Transport::default(),
            since_transport: 0,
            g: 0.0,
            mix: Smoother::new(1.0),
            output: Smoother::new(1.0),
        };
        f.update();
        f
    }

    fn update(&mut self) {
        self.mix.set(self.p.v(11) / 100.0);
        self.output.set(db_to_gain(self.p.v(12)));
    }

    /// Cycles of the LFO per sample, and its phase at sample `n` when it follows a playing transport.
    fn lfo_at(&self, n: usize) -> (f64, Option<f64>) {
        let t = &self.transport;
        let quarters = SYNC_QUARTERS.get(self.p.choice(9)).copied().unwrap_or(0.0);
        let tempo = if t.tempo.is_finite() && t.tempo > 0.0 { t.tempo } else { 120.0 };
        if quarters <= 0.0 {
            return (f64::from(self.p.v(10) / self.sr), None);
        }
        let per_sample = tempo / 60.0 / f64::from(self.sr) / quarters;
        let locked = (t.playing && t.quarters.is_finite())
            .then(|| (t.quarters / quarters + self.since_transport.saturating_add(n as u64) as f64 * per_sample).rem_euclid(1.0));
        (per_sample, locked)
    }

    fn run(&mut self, io: &mut [Vec<f32>], key: Option<&[Vec<f32>]>, frames: usize) {
        let ch = self.filters.len().min(io.len());
        let frames = frames_in(io, frames, ch);
        let mode = self.p.choice(0);
        let base = self.p.v(1);
        let k = 2.0 - 1.96 * (self.p.v(2) / 100.0);
        let drive = db_to_gain(self.p.v(3));
        let env_amount = self.p.v(4) / 100.0 * ENV_OCTAVES;
        let (attack, release) = (time_coef(self.p.v(5), self.sr), time_coef(self.p.v(6), self.sr));
        let lfo_amount = self.p.v(7) / 100.0 * LFO_OCTAVES;
        let shape = self.p.choice(8);
        for n in 0..frames {
            let level = (0..ch)
                .filter_map(|c| key.unwrap_or(io).get(c).and_then(|b| b.get(n)))
                .fold(0.0f32, |a, x| if x.is_finite() { a.max(x.abs()) } else { a });
            let follow = if level > self.env { attack } else { release };
            self.env = flush(level + (self.env - level) * follow);
            let (inc, locked) = self.lfo_at(n);
            let phase = locked.unwrap_or(self.phase);
            self.phase = (phase + inc).rem_euclid(1.0);
            if n % STEP == 0 {
                // Full scale opens all the way; quieter signals in proportion.
                let octaves = env_amount * self.env.min(1.0).sqrt() + lfo_amount * wave(shape, phase);
                let f = (base * 2f32.powf(octaves)).clamp(20.0, self.sr * 0.45);
                self.g = (PI * f / self.sr).tan();
            }
            let (mix, output) = (self.mix.next(), self.output.next());
            for c in 0..ch {
                let (Some(buf), Some(filter)) = (io.get_mut(c), self.filters.get_mut(c)) else { continue };
                let Some(x) = buf.get_mut(n) else { continue };
                let dry = if x.is_finite() { *x } else { 0.0 };
                // Driven into a soft clip that keeps quiet signals at their level.
                let driven = if drive > 1.0 { (dry * drive).tanh() / drive.sqrt() } else { dry };
                let (low, band, high) = filter.tick(driven, self.g, k);
                let wet = match mode {
                    1 => band * k,
                    2 => high,
                    _ => low,
                };
                *x = (dry * (1.0 - mix) + wet * mix) * output;
            }
        }
        self.since_transport = self.since_transport.saturating_add(frames as u64);
    }
}

impl Plugin for AutoFilter {
    param_plumbing!(INFO);

    fn prepare(&mut self, sample_rate: f32, _max_block: usize, channels: usize) {
        self.sr = sane_sr(sample_rate);
        self.filters = vec![Svf::default(); sane_channels(channels)];
        self.mix.set_time(20.0, self.sr);
        self.output.set_time(20.0, self.sr);
        self.update();
        self.reset();
    }

    fn reset(&mut self) {
        self.filters.iter_mut().for_each(|f| *f = Svf::default());
        self.env = 0.0;
        self.phase = 0.0;
        self.since_transport = 0;
        self.mix.snap();
        self.output.snap();
    }

    fn set_transport(&mut self, transport: &Transport) {
        self.transport = *transport;
        self.since_transport = 0;
    }

    fn process(&mut self, io: &mut [Vec<f32>], frames: usize) {
        self.run(io, None, frames);
    }

    fn accepts_key(&self) -> bool {
        true
    }

    fn process_keyed(&mut self, io: &mut [Vec<f32>], key: &[Vec<f32>], frames: usize) {
        self.run(io, Some(key), frames);
    }

    fn tail_samples(&self) -> usize {
        // Time for the resonance to ring out.
        (self.sr * 0.5) as usize
    }
}
