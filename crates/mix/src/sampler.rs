//! What a track's Sampler is handed: its sample, with the zones and slices made to go with it.
//! [`key`] tells when that changed, without allocating; [`source`] makes it, for the control
//! thread (and for the engine itself in an offline render).

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use soundcraft_dsp::plugins::sampler::{LoopMode, ProgramZone, SampleProgram};
use soundcraft_model::{Insert, SamplerLoop, SamplerProgram, Session, SourceAudio, Track, hash_sampler, sampler_sources};

use super::SampleSource;
use super::midi::PoolSample;

const SAMPLER: &str = "sampler";

/// The audio an instrument plays: its sample, or for a Sampler without one, its first zone's.
pub(crate) fn main_audio<'a>(t: &Track, want: &Insert, s: &'a Session) -> Option<&'a Arc<SourceAudio>> {
    want.sample.and_then(|id| s.pool.get(id)).or_else(|| (want.plugin == SAMPLER).then(|| sampler_sources(t).find_map(|id| s.pool.get(id))).flatten())
}

/// Tells one program, with the audio of its zones, from another. Zero without one.
pub(crate) fn key(t: &Track, want: &Insert, s: &Session) -> u64 {
    if want.plugin != SAMPLER || !t.extensions.contains_key(soundcraft_model::SAMPLER_KEY) {
        return 0;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    hash_sampler(t, &mut h);
    for id in sampler_sources(t) {
        s.pool.get(id).map(|a| Arc::as_ptr(a) as usize).hash(&mut h);
    }
    h.finish()
}

struct Programmed {
    main: PoolSample,
    program: SampleProgram,
}

impl SampleSource for Programmed {
    fn sample_rate(&self) -> f32 {
        self.main.sample_rate()
    }
    fn num_channels(&self) -> usize {
        self.main.num_channels()
    }
    fn channel(&self, ch: usize) -> Option<&[f32]> {
        self.main.channel(ch)
    }
    fn program(&self) -> Option<&SampleProgram> {
        Some(&self.program)
    }
}

/// `audio` as the instrument of `t` gets it.
pub(crate) fn source(t: &Track, want: &Insert, s: &Session, audio: &Arc<SourceAudio>) -> Arc<dyn SampleSource> {
    let main = PoolSample(Arc::clone(audio));
    let program = if want.plugin == SAMPLER { SamplerProgram::of(&t.extensions) } else { SamplerProgram::default() };
    if program.zones.is_empty() && program.slices.is_empty() {
        return Arc::new(main);
    }
    let zones = program
        .zones
        .iter()
        // A zone whose audio is missing is left out.
        .filter_map(|z| {
            Some(ProgramZone {
                sample: Arc::new(PoolSample(Arc::clone(s.pool.get(z.source)?))),
                root: z.root,
                keys: (z.key_low, z.key_high),
                vels: (z.vel_low, z.vel_high),
                tune: z.tune,
                gain: soundcraft_dsp::db_to_gain(z.gain_db),
                pan: z.pan,
                start: z.start,
                end: z.end,
                loop_mode: match z.loop_mode {
                    SamplerLoop::Off => LoopMode::Off,
                    SamplerLoop::Forward => LoopMode::Forward,
                    SamplerLoop::PingPong => LoopMode::PingPong,
                },
                loop_start: z.loop_start,
                loop_end: z.loop_end,
                crossfade_ms: z.crossfade_ms,
                one_shot: z.one_shot,
                reverse: z.reverse,
                choke: z.choke,
            })
        })
        .collect();
    Arc::new(Programmed { main, program: SampleProgram { zones, slices: program.slices } })
}
