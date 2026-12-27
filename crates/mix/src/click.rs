use super::db_to_gain;
use soundcraft_model::Session;
use soundcraft_time::Samples;

/// Blip length in seconds.
const LEN_S: f64 = 0.03;

pub fn render(s: &Session, pos: Samples, frames: usize, main: &mut [Vec<f32>]) {
    let sr = s.sample_rate;
    let rate = sr.as_f64();
    let len = (LEN_S * rate) as i64;
    let end = pos.saturating_add(frames as i64);
    let voices = Voices::of(s);
    // Start one blip length early so a click that began in an earlier block still rings into this one.
    let t0 = s.tempo.samples_to_ticks(pos.saturating_sub(len), sr).max(0).saturating_sub(1);
    let interval = configured_interval(s);
    let mut tick = if let Some(interval) = interval {
        // Seed from the preceding subdivision so its blip can ring into this block.
        let t0 = t0.max(0);
        let (start, _) = physical_bar(s, t0);
        t0 - (t0 - start) % interval
    } else {
        t0.saturating_sub(s.tempo.bar_beat_at_tick(t0).tick)
    };
    // Blocks hold a few clicks at most; the guard only protects against a malformed tempo map.
    for _ in 0..4096 {
        let at = s.tempo.tick_to_samples(tick, sr);
        if at >= end {
            break;
        }
        let (accented, next) = if let Some(interval) = interval {
            let (start, end) = physical_bar(s, tick);
            (tick == start, tick.saturating_add(interval).min(end))
        } else {
            let meter = s.tempo.meter_at_tick(tick);
            (s.tempo.bar_beat_at_tick(tick).beat == 1, tick.saturating_add(meter.ticks_per_beat()))
        };
        if at.saturating_add(len) > pos {
            let (hz, amp) = voices.of_click(accented);
            blip(main, at - pos, frames, hz, amp, rate);
        }
        if next <= tick {
            break;
        }
        tick = next;
    }
}

/// Pitch and level of the accented and the normal click, from the session's settings.
struct Voices {
    accent: (f64, f32),
    normal: (f64, f32),
}

impl Voices {
    fn of(s: &Session) -> Voices {
        let gain = f64::from(db_to_gain(s.edit.value("click.volume_db", -6.0).clamp(-60.0, 12.0) as f32));
        let amp = |velocity: f64| (gain * (velocity.clamp(1.0, 127.0) / 127.0)) as f32;
        Voices {
            accent: (note_hz(s.edit.value("click.accent_note", 84.0)), amp(s.edit.value("click.accent_velocity", 127.0))),
            normal: (note_hz(s.edit.value("click.normal_note", 72.0)), amp(s.edit.value("click.normal_velocity", 100.0))),
        }
    }

    fn of_click(&self, accented: bool) -> (f64, f32) {
        if accented { self.accent } else { self.normal }
    }
}

/// Bars of click ahead of a record pass, in the tempo and meter where the pass starts. The clicks
/// stand where that tempo's beats would be just before the start, so the beat runs on into the
/// pass, also when that starts inside a bar. Worked out once, when the pass is started: a tempo
/// edited meanwhile does not move the start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CountIn {
    /// Where the pass starts to play. The timeline stands still there while the click counts.
    pub at: Samples,
    pub bars: u32,
    /// How long the count-in lasts.
    pub len: Samples,
    ticks: i64,
    samples_per_tick: f64,
    /// Ticks of a bar, of a click, and from the start of the bar to `at`.
    bar: i64,
    interval: i64,
    phase: i64,
}

impl CountIn {
    /// `bars` bars (1 to 16) counted in ahead of `at`.
    pub fn new(s: &Session, at: Samples, bars: u32) -> CountIn {
        let tick = s.tempo.samples_to_ticks(at, s.sample_rate);
        let meter = s.tempo.meter_at_tick(tick);
        let bar = meter.ticks_per_bar().max(1);
        let bars = bars.clamp(1, 16);
        let ticks = bar.saturating_mul(i64::from(bars));
        let samples_per_tick = s.sample_rate.as_f64() * 60.0 / (s.tempo.tempo_at_tick(tick).max(1.0) * soundcraft_time::TICKS_PER_QUARTER as f64);
        CountIn {
            at,
            bars,
            len: ((ticks as f64 * samples_per_tick).round() as Samples).max(1),
            ticks,
            samples_per_tick,
            bar,
            interval: configured_interval(s).unwrap_or_else(|| meter.ticks_per_beat()).max(1),
            phase: tick.saturating_sub(physical_bar(s, tick).0),
        }
    }

    /// Where the count-in starts, as if the timeline ran on before [`Self::at`]: before the start
    /// of the session when the pass starts near it.
    pub fn start(&self) -> Samples {
        self.at.saturating_sub(self.len)
    }
}

/// The clicks of `count` in the `frames` from `pos` on, which lies between its start and its end.
/// They sound also with the metronome off for playback.
pub fn render_count_in(s: &Session, count: &CountIn, pos: Samples, frames: usize, main: &mut [Vec<f32>]) {
    let rate = s.sample_rate.as_f64();
    let len = (LEN_S * rate) as i64;
    let end = pos.saturating_add(frames as i64);
    let voices = Voices::of(s);
    // Ticks before the end of the count-in, from one blip length early as in `render`.
    let first = ((pos.saturating_sub(len).saturating_sub(count.at)) as f64 / count.samples_per_tick).floor() as i64;
    let mut tick = first.saturating_sub(1).max(-count.ticks);
    for _ in 0..4096 {
        let in_bar = count.phase.saturating_add(tick).rem_euclid(count.bar);
        let past = in_bar % count.interval;
        let at = count.at.saturating_add((tick as f64 * count.samples_per_tick).round() as i64);
        if tick >= 0 || at >= end {
            break;
        }
        if past == 0 && at.saturating_add(len) > pos {
            let (hz, amp) = voices.of_click(in_bar == 0);
            blip(main, at - pos, frames, hz, amp, rate);
        }
        tick = tick.saturating_add((count.interval - past).min(count.bar - in_bar));
    }
}

fn configured_interval(s: &Session) -> Option<i64> {
    let denominator = s.edit.values.get("click.note_value").copied().filter(|value| super::CLICK_NOTE_DENOMINATORS.contains(value));
    denominator.map(|denominator| {
        let base = (soundcraft_time::TICKS_PER_QUARTER as f64 * 4.0 / denominator).round() as i64;
        let ticks = if s.edit.flag("click.dotted") { base.saturating_mul(3) / 2 } else { base };
        ticks.max(1)
    })
}

fn physical_bar(s: &Session, tick: i64) -> (i64, i64) {
    // Displayed bar numbers can saturate. The meter's tick and span still identify the physical bar.
    let meters = s.tempo.meters();
    let next = meters.partition_point(|meter| meter.tick <= tick);
    let meter = meters.get(next.saturating_sub(1)).copied().unwrap_or_else(|| s.tempo.meter_at_tick(tick));
    let span = meter.ticks_per_bar();
    let start = tick.saturating_sub(tick.saturating_sub(meter.tick).rem_euclid(span));
    let end = start.saturating_add(span);
    (start, meters.get(next).map_or(end, |meter| end.min(meter.tick)))
}

/// Adds one decaying sine blip whose first sample sits `rel` frames into the block (negative
/// when it began before the block) to every channel.
fn blip(main: &mut [Vec<f32>], rel: i64, frames: usize, hz: f64, amp: f32, rate: f64) {
    let len = (LEN_S * rate) as usize;
    let w = std::f64::consts::TAU * hz / rate;
    let first = usize::try_from(-rel).unwrap_or(0);
    for i in first..len {
        let Ok(at) = usize::try_from(rel + i as i64) else { continue };
        if at >= frames {
            break;
        }
        let env = (-6.0 * i as f64 / len as f64).exp() as f32;
        let v = ((w * i as f64).sin() as f32) * env * amp;
        for ch in main.iter_mut() {
            if let Some(d) = ch.get_mut(at) {
                *d += v;
            }
        }
    }
}

/// Click pitch for a MIDI note setting (clamped to the MIDI range).
fn note_hz(note: f64) -> f64 {
    soundcraft_dsp::midi_to_hz(note.clamp(0.0, 127.0))
}
