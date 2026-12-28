//! The factory patches, made from the built-in instruments and effects.

use super::patch::{Patch, PatchKind, PatchPlugin, PatchSend};
use serde_json::{Value, json};

type Settings = &'static [(&'static str, f32)];

fn plugin(id: &str, params: Settings) -> PatchPlugin {
    PatchPlugin { plugin: id.into(), params: params.iter().map(|(k, v)| (k.to_string(), *v)).collect(), bypass: false, state: None, sample: None }
}

fn patch(name: &str, category: &str, kind: PatchKind, icon: &str) -> Patch {
    Patch {
        version: 1,
        name: name.into(),
        category: category.into(),
        kind,
        icon: Some(icon.into()),
        instrument: None,
        midi_effects: Vec::new(),
        inserts: Vec::new(),
        sends: Vec::new(),
        controls: None,
        sampler: None,
        zone_audio: Default::default(),
        members: Vec::new(),
    }
}

/// An instrument patch on the subtractive synth.
fn synth(name: &str, category: &str, icon: &str, params: Settings) -> Patch {
    Patch { instrument: Some(plugin("subtractive_synth", params)), ..patch(name, category, PatchKind::Instrument, icon) }
}

fn drums(name: &str, params: Settings) -> Patch {
    Patch { instrument: Some(plugin("drum_synth", params)), ..patch(name, "Drums", PatchKind::Instrument, "drum") }
}

impl Patch {
    fn fx(mut self, id: &str, params: Settings) -> Patch {
        self.inserts.push(Some(plugin(id, params)));
        self
    }

    fn midi(mut self, kind: &str, params: Value) -> Patch {
        self.midi_effects.push(json!({"type": kind, "params": params}));
        self
    }

    /// A send to the shared hall or echo, which is made with the patch when the session has none.
    fn hall(mut self, level_db: f32) -> Patch {
        let returns = vec![plugin("plate_reverb", &[("mix", 100.0), ("decay", 2.4), ("pre_delay", 25.0), ("low_cut", 180.0)])];
        self.sends.push(PatchSend { bus: "Hall".into(), level_db, pan: 0.0, pre_fader: false, returns });
        self
    }

    fn echo(mut self, level_db: f32) -> Patch {
        let returns = vec![plugin("mod_delay", &[("mix", 100.0), ("time", 375.0), ("feedback", 35.0), ("lpf", 5000.0)])];
        self.sends.push(PatchSend { bus: "Echo".into(), level_db, pan: 0.0, pre_fader: false, returns });
        self
    }
}

pub(crate) fn all() -> Vec<Patch> {
    use PatchKind::{Audio, Aux};
    // Waves: 0 sine, 1 triangle, 2 saw, 3 square, 4 and 5 noise.
    vec![
        synth(
            "Round Sub",
            "Bass",
            "synth",
            &[
                ("osc1_wave", 0.0),
                ("osc2_wave", 1.0),
                ("osc2_semitones", -12.0),
                ("osc2_detune", 0.0),
                ("osc_mix", 25.0),
                ("cutoff", 900.0),
                ("resonance", 5.0),
                ("filter_env_amount", 0.0),
                ("amp_attack", 6.0),
                ("amp_sustain", 90.0),
                ("amp_release", 120.0),
                ("level", -6.0),
            ],
        )
        .fx("compressor", &[("threshold", -18.0), ("ratio", 3.0), ("makeup", 2.0)]),
        synth(
            "Saw Bass",
            "Bass",
            "synth",
            &[
                ("osc1_wave", 2.0),
                ("osc2_wave", 2.0),
                ("osc2_semitones", -12.0),
                ("osc_mix", 45.0),
                ("cutoff", 650.0),
                ("resonance", 30.0),
                ("filter_env_amount", 45.0),
                ("filter_decay", 220.0),
                ("filter_sustain", 10.0),
                ("amp_sustain", 75.0),
                ("amp_release", 140.0),
                ("level", -7.0),
            ],
        )
        .fx("saturator", &[("drive", 6.0), ("tone", 6000.0), ("output", -3.0)]),
        synth(
            "Rubber Square Bass",
            "Bass",
            "synth",
            &[
                ("osc1_wave", 3.0),
                ("osc2_wave", 0.0),
                ("osc2_semitones", -12.0),
                ("cutoff", 500.0),
                ("resonance", 40.0),
                ("filter_env_amount", 55.0),
                ("filter_decay", 130.0),
                ("filter_sustain", 0.0),
                ("amp_decay", 260.0),
                ("amp_sustain", 40.0),
                ("glide", 45.0),
                ("level", 1.0),
            ],
        )
        .fx("compressor", &[("threshold", -20.0), ("ratio", 4.0), ("makeup", 2.0)]),
        synth(
            "Bright Lead",
            "Lead",
            "synth",
            &[
                ("osc1_wave", 2.0),
                ("osc2_wave", 2.0),
                ("osc2_detune", 12.0),
                ("cutoff", 4500.0),
                ("resonance", 15.0),
                ("amp_sustain", 85.0),
                ("amp_release", 220.0),
                ("glide", 30.0),
                ("level", -3.0),
            ],
        )
        .fx("mod_delay", &[("time", 300.0), ("feedback", 25.0), ("mix", 18.0)])
        .hall(-18.0),
        synth(
            "Hollow Lead",
            "Lead",
            "synth",
            &[
                ("osc1_wave", 3.0),
                ("osc2_wave", 1.0),
                ("osc2_semitones", 12.0),
                ("osc_mix", 35.0),
                ("cutoff", 2600.0),
                ("resonance", 25.0),
                ("amp_attack", 12.0),
                ("amp_sustain", 80.0),
                ("level", -3.0),
            ],
        )
        .fx("chorus", &[("rate", 0.9), ("depth", 35.0), ("mix", 30.0)])
        .echo(-16.0),
        synth(
            "Arp Runner",
            "Lead",
            "keys",
            &[
                ("osc1_wave", 2.0),
                ("osc2_wave", 3.0),
                ("cutoff", 2200.0),
                ("resonance", 30.0),
                ("filter_env_amount", 40.0),
                ("filter_decay", 180.0),
                ("amp_decay", 160.0),
                ("amp_sustain", 30.0),
                ("amp_release", 90.0),
                ("level", 6.0),
            ],
        )
        .fx("gain", &[("gain", 3.0)])
        .midi("arpeggiator", json!({"octaves": 2}))
        .echo(-14.0),
        synth(
            "Warm Pad",
            "Pad",
            "keys",
            &[
                ("osc1_wave", 2.0),
                ("osc2_wave", 2.0),
                ("osc2_detune", 14.0),
                ("cutoff", 1500.0),
                ("resonance", 10.0),
                ("filter_env_amount", 20.0),
                ("filter_attack", 900.0),
                ("amp_attack", 500.0),
                ("amp_sustain", 85.0),
                ("amp_release", 1600.0),
                ("level", -2.0),
            ],
        )
        .fx("chorus", &[("rate", 0.4), ("depth", 55.0), ("mix", 45.0)])
        .hall(-12.0),
        synth(
            "Glass Pad",
            "Pad",
            "keys",
            &[
                ("osc1_wave", 1.0),
                ("osc2_wave", 0.0),
                ("osc2_semitones", 12.0),
                ("osc_mix", 40.0),
                ("cutoff", 5000.0),
                ("amp_attack", 700.0),
                ("amp_sustain", 90.0),
                ("amp_release", 2400.0),
                ("level", -2.0),
            ],
        )
        .fx("phaser", &[("rate", 0.15), ("depth", 50.0), ("mix", 30.0)])
        .hall(-9.0),
        synth(
            "Dark Drift",
            "Pad",
            "keys",
            &[
                ("osc1_wave", 3.0),
                ("osc2_wave", 2.0),
                ("osc2_semitones", -12.0),
                ("osc2_detune", -18.0),
                ("cutoff", 700.0),
                ("resonance", 25.0),
                ("amp_attack", 1200.0),
                ("amp_sustain", 95.0),
                ("amp_release", 2000.0),
                ("level", 6.0),
            ],
        )
        .fx("gain", &[("gain", 2.0)])
        .fx("flanger", &[("rate", 0.08), ("depth", 60.0), ("mix", 30.0)])
        .hall(-12.0),
        synth(
            "Chord Pad",
            "Pad",
            "keys",
            &[("osc1_wave", 2.0), ("osc2_wave", 1.0), ("cutoff", 1800.0), ("amp_attack", 260.0), ("amp_release", 1200.0), ("level", -11.0)],
        )
        .midi("chord", json!({"mode": "scale", "scale": "major", "steps": [0, 2, 4]}))
        .hall(-12.0),
        synth(
            "Short Pluck",
            "Pluck",
            "note",
            &[
                ("osc1_wave", 2.0),
                ("osc2_wave", 3.0),
                ("cutoff", 900.0),
                ("resonance", 25.0),
                ("filter_env_amount", 65.0),
                ("filter_decay", 140.0),
                ("filter_sustain", 0.0),
                ("amp_attack", 1.0),
                ("amp_decay", 280.0),
                ("amp_sustain", 0.0),
                ("amp_release", 200.0),
                ("level", 6.0),
            ],
        )
        .fx("gain", &[("gain", 8.5)])
        .echo(-15.0),
        synth(
            "Soft Mallet",
            "Pluck",
            "note",
            &[
                ("osc1_wave", 0.0),
                ("osc2_wave", 1.0),
                ("osc2_semitones", 12.0),
                ("osc_mix", 30.0),
                ("cutoff", 4000.0),
                ("filter_env_amount", 0.0),
                ("amp_attack", 1.0),
                ("amp_decay", 700.0),
                ("amp_sustain", 0.0),
                ("amp_release", 500.0),
                ("level", 2.0),
            ],
        )
        .hall(-12.0),
        synth(
            "Nylon Pick",
            "Pluck",
            "guitar",
            &[
                ("osc1_wave", 1.0),
                ("osc2_wave", 2.0),
                ("osc_mix", 30.0),
                ("cutoff", 1600.0),
                ("filter_env_amount", 40.0),
                ("filter_decay", 250.0),
                ("amp_attack", 2.0),
                ("amp_decay", 900.0),
                ("amp_sustain", 0.0),
                ("amp_release", 300.0),
                ("level", 3.0),
            ],
        )
        .fx("room_reverb", &[("mix", 14.0), ("decay", 0.8)]),
        synth(
            "Electric Keys",
            "Keys",
            "keys",
            &[
                ("osc1_wave", 0.0),
                ("osc2_wave", 1.0),
                ("osc2_semitones", 12.0),
                ("osc_mix", 25.0),
                ("cutoff", 3200.0),
                ("filter_env_amount", 20.0),
                ("amp_attack", 2.0),
                ("amp_decay", 1400.0),
                ("amp_sustain", 25.0),
                ("amp_release", 350.0),
                ("level", 0.0),
            ],
        )
        .fx("chorus", &[("rate", 1.2), ("depth", 30.0), ("mix", 30.0)])
        .fx("room_reverb", &[("mix", 12.0)]),
        synth(
            "Stage Organ",
            "Keys",
            "keys",
            &[
                ("osc1_wave", 0.0),
                ("osc2_wave", 0.0),
                ("osc2_semitones", 12.0),
                ("osc2_detune", 2.0),
                ("cutoff", 8000.0),
                ("resonance", 0.0),
                ("filter_env_amount", 0.0),
                ("amp_attack", 4.0),
                ("amp_sustain", 100.0),
                ("amp_release", 60.0),
                ("velocity", 0.0),
                ("level", -2.0),
            ],
        )
        .fx("phaser", &[("rate", 5.0), ("depth", 25.0), ("mix", 25.0)]),
        synth(
            "Brass Stab",
            "Keys",
            "synth",
            &[
                ("osc1_wave", 2.0),
                ("osc2_wave", 2.0),
                ("osc2_detune", 9.0),
                ("cutoff", 800.0),
                ("filter_env_amount", 55.0),
                ("filter_attack", 60.0),
                ("filter_sustain", 45.0),
                ("amp_attack", 25.0),
                ("amp_sustain", 75.0),
                ("amp_release", 180.0),
                ("level", -2.0),
            ],
        )
        .fx("room_reverb", &[("mix", 18.0), ("decay", 1.0)]),
        drums("Studio Kit", &[("level", -2.0)]).fx("compressor", &[("threshold", -14.0), ("ratio", 2.5), ("attack", 20.0), ("makeup", 1.0)]),
        drums("Punch Kit", &[("kick_decay", 320.0), ("snare_snappy", 75.0), ("hat_decay", 50.0), ("level", -5.0)])
            .fx("saturator", &[("drive", 8.0), ("output", -4.0)])
            .fx("compressor", &[("threshold", -18.0), ("ratio", 4.0), ("attack", 15.0), ("makeup", 2.0)]),
        drums(
            "Deep Kit",
            &[("kick_tune", -4.0), ("kick_decay", 900.0), ("snare_tune", -3.0), ("tom_tune", -4.0), ("hat_decay", 60.0), ("level", -6.0)],
        )
        .fx("eq_7band", &[("low_shelf_gain", 2.0), ("high_shelf_gain", -3.0)]),
        drums("Lo-Fi Kit", &[("kick_tune", 2.0), ("snare_decay", 160.0), ("level", -2.0)])
            .fx("lofi", &[("bits", 10.0), ("sample_rate", 16000.0), ("mix", 100.0)])
            .fx("eq_1band", &[("type", 0.0), ("freq", 3000.0), ("gain", -3.0)]),
        synth(
            "Noise Riser",
            "FX",
            "star",
            &[
                ("osc1_wave", 4.0),
                ("osc2_wave", 4.0),
                ("cutoff", 900.0),
                ("resonance", 45.0),
                ("filter_env_amount", 80.0),
                ("filter_attack", 3000.0),
                ("filter_sustain", 100.0),
                ("amp_attack", 700.0),
                ("amp_release", 900.0),
                ("level", 0.0),
            ],
        )
        .fx("gain", &[("gain", 15.0)])
        .hall(-10.0),
        synth(
            "Laser Drop",
            "FX",
            "star",
            &[
                ("osc1_wave", 3.0),
                ("osc2_wave", 2.0),
                ("osc2_semitones", 7.0),
                ("cutoff", 300.0),
                ("resonance", 75.0),
                ("filter_env_amount", 95.0),
                ("filter_decay", 500.0),
                ("filter_sustain", 0.0),
                ("glide", 400.0),
                ("level", -5.0),
            ],
        )
        .echo(-10.0),
        synth(
            "Metal Wash",
            "FX",
            "star",
            &[
                ("osc1_wave", 3.0),
                ("osc2_wave", 3.0),
                ("osc2_semitones", 6.0),
                ("cutoff", 3500.0),
                ("amp_attack", 300.0),
                ("amp_release", 2500.0),
                ("level", 2.0),
            ],
        )
        .fx("ring_mod", &[("frequency", 620.0), ("mix", 55.0)])
        .hall(-8.0),
        patch("Clear Vocal", "Vocal", Audio, "microphone")
            .fx("eq_7band", &[("hpf_on", 1.0), ("hpf_freq", 90.0), ("low_mid_gain", -2.0), ("high_shelf_gain", 2.5)])
            .fx("compressor", &[("threshold", -20.0), ("ratio", 3.0), ("attack", 8.0), ("release", 120.0), ("makeup", 4.0)])
            .fx("de_esser", &[("freq", 6500.0), ("threshold", -30.0), ("range", 6.0)])
            .hall(-18.0),
        patch("Warm Vocal", "Vocal", Audio, "microphone")
            .fx("eq_7band", &[("hpf_on", 1.0), ("hpf_freq", 70.0), ("low_shelf_gain", 1.5), ("high_mid_gain", -1.5)])
            .fx("compressor", &[("threshold", -22.0), ("ratio", 2.5), ("attack", 25.0), ("makeup", 4.0)])
            .fx("saturator", &[("drive", 3.0), ("tone", 9000.0), ("output", -2.0)])
            .fx("room_reverb", &[("mix", 12.0), ("decay", 0.9)]),
        patch("Radio Voice", "Vocal", Audio, "microphone")
            .fx("eq_7band", &[("hpf_on", 1.0), ("hpf_freq", 450.0), ("lpf_on", 1.0), ("lpf_freq", 3400.0), ("mid_gain", 4.0)])
            .fx("compressor", &[("threshold", -26.0), ("ratio", 8.0), ("makeup", 8.0)])
            .fx("saturator", &[("drive", 9.0), ("output", -6.0)]),
        patch("Echo Vocal", "Vocal", Audio, "microphone")
            .fx("eq_7band", &[("hpf_on", 1.0), ("hpf_freq", 100.0)])
            .fx("compressor", &[("threshold", -20.0), ("ratio", 3.0), ("makeup", 3.0)])
            .echo(-12.0)
            .hall(-16.0),
        patch("Mix Glue", "Bus", Aux, "sum")
            .fx("compressor", &[("threshold", -16.0), ("ratio", 2.0), ("attack", 30.0), ("release", 200.0), ("makeup", 2.0)]),
        patch("Drum Bus", "Bus", Aux, "sum")
            .fx("eq_7band", &[("low_shelf_gain", 1.5), ("low_mid_gain", -2.0), ("high_shelf_gain", 1.5)])
            .fx("compressor", &[("threshold", -18.0), ("ratio", 4.0), ("attack", 12.0), ("release", 90.0), ("makeup", 3.0), ("mix", 70.0)]),
        patch("Master Finish", "Bus", Aux, "sum")
            .fx("eq_7band", &[("hpf_on", 1.0), ("hpf_freq", 28.0), ("high_shelf_gain", 1.0)])
            .fx("compressor", &[("threshold", -12.0), ("ratio", 1.5), ("attack", 40.0), ("makeup", 1.0)])
            .fx("maximizer", &[("threshold", -3.0), ("ceiling", -0.5)]),
        patch("Filter Pump", "Electronic", Aux, "speaker").fx(
            "auto_filter",
            &[("cutoff", 500.0), ("resonance", 45.0), ("env_amount", 0.0), ("lfo_amount", 70.0), ("lfo_shape", 2.0), ("lfo_sync", 3.0)],
        ),
        patch("Slow Sweep", "Electronic", Aux, "speaker").fx(
            "auto_filter",
            &[("cutoff", 900.0), ("resonance", 55.0), ("env_amount", 0.0), ("lfo_amount", 80.0), ("lfo_shape", 1.0), ("lfo_sync", 7.0)],
        ),
        patch("Touch Wah", "Electronic", Audio, "guitar").fx(
            "auto_filter",
            &[("mode", 1.0), ("cutoff", 350.0), ("resonance", 70.0), ("env_amount", 80.0), ("env_release", 120.0), ("drive", 6.0)],
        ),
        patch("Ducked Ping-Pong", "Electronic", Aux, "speaker")
            .fx("mod_delay", &[("time", 375.0), ("feedback", 45.0), ("mix", 100.0), ("lpf", 6000.0), ("pingpong", 1.0), ("duck", 70.0)]),
        patch("Wide Space", "Bus", Aux, "speaker")
            .fx("room_reverb", &[("mix", 100.0), ("decay", 3.5), ("size", 85.0), ("width", 100.0), ("low_cut", 200.0)]),
    ]
}
