//! How a mix or an audio file measures (`audio.analyze`), for whoever made it without hearing it: loudness, peaks and
//! clipping, how the energy lies over the spectrum, stereo, and how the sections and tracks compare.

#[cfg(not(target_arch = "wasm32"))]
use crate::io::PreviewSource;
use crate::{Engine, EngineError, Result};
use serde_json::{Value, json};
use soundcraft_dsp::meter::LoudnessMeter;
use soundcraft_dsp::{MIN_DB, spectrum};
use soundcraft_mix::RangeRender;
use soundcraft_model::{MarkerKind, Session, TrackId};
use soundcraft_time::{Range, Samples};
use std::path::PathBuf;
use std::sync::Arc;

pub const ID: &str = "audio.analyze";
/// The longest audio measured in one go.
const MAX_SECONDS: f64 = 3600.0;
pub const MAX_TRACKS: usize = 32;
const FFT: usize = 4096;
/// A sample of this level is as loud as 16 bits can say.
const FULL: f32 = 0.9999;
/// So many of them in a row are a clipped wave, not one that just reaches full scale.
const RUN: u32 = 3;
/// Below this nothing is heard.
const SILENCE: f32 = 0.001;
const BANDS: [(&str, f32, f32); 7] = [
    ("sub", 20.0, 60.0),
    ("bass", 60.0, 250.0),
    ("low_mid", 250.0, 500.0),
    ("mid", 500.0, 2000.0),
    ("high_mid", 2000.0, 4000.0),
    ("high", 4000.0, 10_000.0),
    ("air", 10_000.0, 20_000.0),
];
/// Sections of equal length, where the audio has none of its own.
#[cfg(not(target_arch = "wasm32"))]
const EQUAL_PARTS: f64 = 16.0;

/// A named stretch of the song.
#[derive(Debug, Clone)]
pub struct Section {
    pub name: String,
    pub range: Range,
}

/// The parts of the song: the sections of its arrangement, or else what its markers tell. One goes to the next marker, a
/// stored selection has its own end.
pub fn sections(s: &Session) -> Vec<Section> {
    let parts = crate::cmd::arrangement::parts(s);
    if !parts.is_empty() {
        let of = parts.into_iter().map(|x| Section { name: x.name, range: Range::new(x.start, x.end) });
        return of.filter(|x| !x.range.is_empty()).collect();
    }
    let end = s.content_end();
    let mut all: Vec<_> = s.markers.iter().filter(|m| m.track.is_none() && m.kind != MarkerKind::None).collect();
    all.sort_by_key(|m| (m.start, m.number));
    let next = |after: Samples| all.iter().filter(|m| m.kind == MarkerKind::Marker).map(|m| m.start).find(|start| *start > after).unwrap_or(end);
    let of = all
        .iter()
        .map(|m| Section { name: m.name.clone(), range: Range::new(m.start, if m.kind == MarkerKind::Selection { m.end } else { next(m.start) }) });
    of.filter(|x| !x.range.is_empty()).collect()
}

/// What is measured, ready to be done on any thread.
pub struct Job {
    what: What,
}

enum What {
    #[cfg(not(target_arch = "wasm32"))]
    File {
        source: PreviewSource,
        path: PathBuf,
    },
    Mix {
        session: Arc<Session>,
        range: Range,
        tracks: Vec<TrackId>,
    },
}

impl Job {
    /// The audio file at `path`, once it may be read.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn file(path: PathBuf) -> Result<Job> {
        Ok(Job { what: What::File { source: PreviewSource::open(&path)?, path } })
    }

    #[cfg(target_arch = "wasm32")]
    pub fn file(_: PathBuf) -> Result<Job> {
        Err(bad("audio files can't be measured in the browser: leave out `path` to measure the mix"))
    }

    /// The main mix over `range`, and each of `tracks` as it is heard alone.
    pub fn mix(e: &Engine, range: Range, tracks: Vec<TrackId>) -> Result<Job> {
        if range.is_empty() {
            return Err(bad("there is nothing to measure: the range is empty"));
        }
        if e.session().sample_rate.seconds(range.len()) * (tracks.len() + 1) as f64 > MAX_SECONDS {
            return Err(bad("an hour of audio at most is measured in one go, each track counted: give a range or fewer tracks"));
        }
        Ok(Job { what: What::Mix { session: e.session_arc(), range, tracks } })
    }

    pub fn run(self) -> Result<Value> {
        match self.what {
            #[cfg(not(target_arch = "wasm32"))]
            What::File { source, path } => file(source, &path),
            What::Mix { session, range, tracks } => mix(&session, range, &tracks),
        }
    }
}

fn bad(why: impl Into<String>) -> EngineError {
    EngineError::BadParams(ID.into(), why.into())
}

#[cfg(not(target_arch = "wasm32"))]
fn file(source: PreviewSource, path: &std::path::Path) -> Result<Value> {
    let failed = |why: String| EngineError::Io(format!("{}: {why}", path.display()));
    let (mut decoder, _) = source.decoder(|| true).map_err(EngineError::Io)?;
    let (rate, channels, frames) = (decoder.info().sample_rate, usize::from(decoder.info().channels), decoder.info().frames);
    let seconds = frames as f64 / f64::from(rate.max(1));
    if seconds > MAX_SECONDS {
        return Err(bad("an hour of audio at most is measured in one go"));
    }
    let part = (seconds / EQUAL_PARTS).max(1.0) * f64::from(rate);
    let count = (frames as f64 / part.max(1.0)).ceil() as i64;
    let parts = (0..count)
        .map(|i| Section { name: String::new(), range: Range::new((i as f64 * part) as i64, (((i + 1) as f64 * part) as i64).min(frames as i64)) });
    let mut all = Measure::new(rate as f32, channels, parts.collect());
    while let Some(block) = decoder.next_block().map_err(|e| failed(e.to_string()))? {
        let n = block.channels.iter().map(Vec::len).min().unwrap_or(0);
        all.feed(&block.channels, n);
    }
    let mut reply = all.finish(0);
    reply["path"] = json!(path);
    Ok(reply)
}

fn mix(s: &Session, range: Range, tracks: &[TrackId]) -> Result<Value> {
    let mut parts = sections(s);
    parts.retain_mut(|x| {
        x.range = Range::new(x.range.start.max(range.start) - range.start, x.range.end.min(range.end) - range.start);
        !x.range.is_empty()
    });
    let mut missing = Vec::new();
    let mut failed = Vec::new();
    let mut measured = |of: &Session, parts: Vec<Section>| -> Result<Value> {
        let before = soundcraft_mix::read_failures_by_source(of);
        let mut render = RangeRender::new(of, None, range, 1024);
        let mut all = Measure::new(of.sample_rate.as_f64() as f32, soundcraft_mix::main_channels(of), parts);
        while let Some((block, n)) = render.next_block(of) {
            all.feed(block, n);
        }
        if soundcraft_mix::read_failures_since(of, render.rendered(), &before) > 0 {
            return Err(EngineError::Io("a streamed source could not be read".into()));
        }
        for m in crate::io::missing_audio(of, &render.tracks_heard(of), range) {
            if !missing.contains(&m) {
                missing.push(m);
            }
        }
        crate::io::note_failed_plugins(&mut failed, of, &render.failed_plugins(of));
        Ok(all.finish(range.start))
    };
    let mut reply = measured(s, parts)?;
    let mut alone = Vec::new();
    for id in tracks {
        let one = measured(&crate::io::stem_session(s, *id, range), Vec::new())?;
        let name = s.track(*id).map(|t| t.name.clone());
        let mut kept = json!({"track": id, "name": name});
        for key in ["lufs", "peak_db", "true_peak_db", "crest_db", "bands", "stereo"] {
            kept[key] = one[key].clone();
        }
        alone.push(kept);
    }
    (reply["start"], reply["end"]) = (json!(range.start), json!(range.end));
    if !tracks.is_empty() {
        reply["tracks"] = json!(alone);
    }
    crate::io::report_missing_audio(&mut reply, &missing);
    crate::io::report_failed_plugins(&mut reply, &failed);
    Ok(reply)
}

/// `db`, or null for silence.
fn level(db: f32) -> Value {
    if db > MIN_DB && db.is_finite() { json!((f64::from(db) * 10.0).round() / 10.0) } else { Value::Null }
}

fn power_db(power: f64) -> f32 {
    if power > 0.0 { (10.0 * power.log10()) as f32 } else { MIN_DB }
}

struct Measure {
    rate: f32,
    loud: LoudnessMeter,
    loudest: f32,
    frames: usize,
    peak: f32,
    full: u64,
    runs: u64,
    /// Samples at full scale in a row, by channel.
    row: Vec<u32>,
    /// Power of left, right, and the two multiplied.
    power: [f64; 3],
    /// What the next spectrum is made of, left and right.
    window: [Vec<f32>; 2],
    bands: [f64; BANDS.len()],
    /// Where sound begins and where it ends.
    sound: Option<(usize, usize)>,
    channels: usize,
    parts: Vec<Section>,
    /// A meter for each part from its first sample to its last, as parts can overlap, and then its loudness.
    meters: Vec<Option<LoudnessMeter>>,
    done: Vec<f32>,
}

impl Measure {
    /// `parts` count from the first sample fed.
    fn new(rate: f32, channels: usize, parts: Vec<Section>) -> Measure {
        Measure {
            rate,
            loud: LoudnessMeter::new(rate, channels),
            loudest: MIN_DB,
            frames: 0,
            peak: 0.0,
            full: 0,
            runs: 0,
            row: vec![0; channels],
            power: [0.0; 3],
            window: [Vec::new(), Vec::new()],
            bands: [0.0; BANDS.len()],
            sound: None,
            channels,
            meters: parts.iter().map(|_| None).collect(),
            done: vec![MIN_DB; parts.len()],
            parts,
        }
    }

    fn feed(&mut self, block: &[Vec<f32>], n: usize) {
        self.loud.process(block, n);
        if self.loud.measured_secs() >= 3.0 {
            self.loudest = self.loudest.max(self.loud.short_term_lufs());
        }
        for (row, channel) in self.row.iter_mut().zip(block) {
            for x in channel.iter().take(n) {
                let x = x.abs();
                self.peak = self.peak.max(x);
                if x >= FULL {
                    self.full += 1;
                    *row += 1;
                    self.runs += u64::from(*row == RUN);
                } else {
                    *row = 0;
                }
            }
        }
        let left = block.first().map_or(&[][..], |c| c.get(..n).unwrap_or(c));
        let right = block.get(1).map_or(left, |c| c.get(..n).unwrap_or(c));
        for (i, (l, r)) in left.iter().zip(right).enumerate() {
            let (l, r) = (f64::from(*l), f64::from(*r));
            self.power[0] += l * l;
            self.power[1] += r * r;
            self.power[2] += l * r;
            if l.abs().max(r.abs()) > f64::from(SILENCE) {
                let at = self.frames + i;
                self.sound = Some((self.sound.map_or(at, |s| s.0), at + 1));
            }
        }
        for (window, channel) in self.window.iter_mut().zip([left, right]) {
            window.extend_from_slice(channel);
        }
        while self.window[0].len() >= FFT {
            self.spectrum();
        }
        self.feed_parts(block, n);
        self.frames += n;
    }

    fn feed_parts(&mut self, block: &[Vec<f32>], n: usize) {
        for ((part, meter), done) in self.parts.iter().zip(&mut self.meters).zip(&mut self.done) {
            let at = |x: Samples| usize::try_from(x).unwrap_or(0).saturating_sub(self.frames).min(n);
            let (start, end) = (at(part.range.start), at(part.range.end));
            if start >= end {
                continue;
            }
            let cut: Vec<Vec<f32>> = block.iter().map(|c| c.get(start..end).unwrap_or_default().to_vec()).collect();
            let open = meter.get_or_insert_with(|| LoudnessMeter::new(self.rate, self.channels));
            open.process(&cut, end - start);
            if end < n {
                *done = open.integrated_lufs();
                *meter = None;
            }
        }
    }

    /// Adds the spectrum of the next window, which is as if followed by silence where it isn't full.
    fn spectrum(&mut self) {
        for window in &mut self.window {
            for (bin, db) in spectrum::magnitude_db(window, FFT).into_iter().enumerate() {
                let hz = spectrum::bin_hz(bin, FFT, self.rate);
                if db > MIN_DB
                    && let Some(band) = BANDS.iter().position(|(_, from, to)| (*from..*to).contains(&hz))
                    && let Some(sum) = self.bands.get_mut(band)
                {
                    *sum += 10.0_f64.powf(f64::from(db) / 10.0);
                }
            }
            window.drain(..FFT.min(window.len()));
        }
    }

    fn finish(mut self, origin: Samples) -> Value {
        if !self.window[0].is_empty() {
            self.spectrum();
        }
        for (meter, done) in self.meters.iter_mut().zip(&mut self.done) {
            if let Some(meter) = meter.take() {
                *done = meter.integrated_lufs();
            }
        }
        self.loud.flush_true_peak();
        let seconds = |frames: usize| (frames as f64 / f64::from(self.rate) * 1000.0).round() / 1000.0;
        let (lufs, true_peak) = (self.loud.integrated_lufs(), self.loud.true_peak_db());
        let peak = soundcraft_dsp::gain_to_db(self.peak);
        let mean = |power: f64| power / self.frames.max(1) as f64;
        let rms = power_db(mean(self.power[0] + self.power[1]) / 2.0);
        let total: f64 = self.bands.iter().sum();
        let shares: Vec<f32> = self.bands.iter().map(|b| power_db(b / total.max(f64::MIN_POSITIVE))).collect();
        let bands =
            BANDS.iter().zip(&shares).map(|((name, from, to), db)| json!({"band": name, "from_hz": from, "to_hz": to, "share_db": level(*db)}));
        let both = (self.power[0] * self.power[1]).sqrt();
        let correlation = (self.channels == 2 && both > 0.0).then(|| (self.power[2] / both * 100.0).round() / 100.0);
        let balance = power_db(self.power[1]) - power_db(self.power[0]);
        let head = self.sound.map_or(self.frames, |s| s.0);
        let tail = self.sound.map_or(0, |s| self.frames - s.1);

        let mut findings: Vec<String> = Vec::new();
        if self.sound.is_none() {
            findings.push("nothing is heard".into());
        }
        if self.runs > 0 {
            findings.push(format!("it clips: {} times {RUN} samples or more in a row are at full scale", self.runs));
        } else if true_peak > 0.0 {
            findings.push(format!("the true peak is {true_peak:.1} dBTP: it can clip when it is played or encoded"));
        }
        if correlation.is_some_and(|c| c < 0.0) {
            findings.push("left and right work against each other: parts of it are lost in mono".into());
        }
        if self.channels == 2 && self.sound.is_some() && balance.abs() > 3.0 {
            findings.push(format!("it leans to the {} by {:.1} dB", if balance > 0.0 { "right" } else { "left" }, balance.abs()));
        }
        if seconds(head) > 1.0 && self.sound.is_some() {
            findings.push(format!("it begins with {:.1} s of silence", seconds(head)));
        }
        let sections: Vec<Value> = self
            .parts
            .iter()
            .zip(&self.done)
            .map(|(x, lufs)| {
                let (start, end) = (x.range.start.saturating_add(origin), x.range.end.saturating_add(origin));
                let mut v = json!({"start": start, "end": end, "lufs": level(*lufs)});
                if !x.name.is_empty() {
                    v["name"] = json!(x.name);
                }
                v
            })
            .collect();
        json!({
            "seconds": seconds(self.frames),
            "sample_rate": self.rate,
            "channels": self.channels,
            "lufs": level(lufs),
            "loudest_lufs": level(self.loudest),
            "peak_db": level(peak),
            "true_peak_db": level(true_peak),
            "crest_db": if rms > MIN_DB { level(peak - rms) } else { Value::Null },
            "clipping": {"samples": self.full, "runs": self.runs},
            "bands": bands.collect::<Vec<_>>(),
            "stereo": {"correlation": correlation, "balance_db": if self.channels == 2 && self.sound.is_some() { level(balance) } else { Value::Null }},
            "silence": {"before": seconds(head), "after": seconds(tail)},
            "sections": sections,
            "findings": findings,
        })
    }
}
