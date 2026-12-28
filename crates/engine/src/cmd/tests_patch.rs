use super::*;
use soundcraft_model::{Clip, ClipContent, time::Range};

/// A two-bar phrase on a new instrument track of an empty session.
fn phrase(e: &mut Engine, category: &str) -> TrackId {
    e.execute("session.new", &json!({"replace": true})).unwrap();
    let t = TrackId(e.execute("track.new", &json!({"name": "T", "kind": "instrument"})).unwrap()["tracks"][0].as_u64().unwrap());
    let rate = e.session().sample_rate.hz() as i64;
    e.execute("midi.new_clip", &json!({"track": t.0, "start": 0, "length": rate * 4})).unwrap();
    let keys: &[u8] = match category {
        "Bass" => &[36, 43, 41, 36],
        "Drums" => &[36, 42, 38, 42],
        _ => &[60, 64, 67, 72],
    };
    let clip = e.session().track(t).unwrap().clips()[0].id;
    for i in 0..8 {
        e.execute(
            "midi.note_add",
            &json!({"clip": clip.0, "pitch": keys[i % 4], "start_ticks": 960 * i as i64, "length_ticks": 800, "velocity": 100}),
        )
        .unwrap();
    }
    t
}

/// The loudness of the loudest half second, and the peak, of four seconds of the mix.
fn level(e: &Engine) -> (f32, f32) {
    let rate = e.session().sample_rate.hz() as usize;
    let mix = soundcraft_mix::render_range(e.session(), Range::new(0, 4 * rate as i64), 512);
    let peak = mix.iter().flatten().fold(0.0f32, |a, x| a.max(x.abs()));
    let windows = mix.iter().flat_map(|c| c.chunks(rate / 2)).map(|w| (w.iter().map(|x| x * x).sum::<f32>() / w.len() as f32).sqrt());
    (20.0 * windows.fold(1.0e-6f32, f32::max).log10(), peak)
}

#[test]
fn every_factory_patch_loads_whole_and_the_instruments_are_level_matched() {
    let factory = crate::cmd::patch_factory::all();
    assert!(factory.len() >= 30);
    let mut e = Engine::default();
    let mut loud = Vec::new();
    for p in &factory {
        let t = phrase(&mut e, &p.category);
        let reply = e.execute("patch.load", &json!({"name": p.name, "track": t.0, "new": p.kind != PatchKind::Instrument})).unwrap();
        assert_eq!(reply["notes"], json!([]), "{}", p.name);
        let loaded = TrackId(reply["track"].as_u64().unwrap());
        let tr = e.session().track(loaded).unwrap();
        assert_eq!(tr.mixer.inserts.iter().flatten().count(), p.inserts.len(), "{}", p.name);
        assert_eq!(soundcraft_mix::read_midi_fx(&tr.extensions).len(), p.midi_effects.len(), "{}", p.name);
        for x in p.instrument.iter().chain(p.inserts.iter().flatten()).chain(p.sends.iter().flat_map(|s| &s.returns)) {
            let info = soundcraft_dsp::plugin_info(&x.plugin).unwrap();
            for (id, v) in &x.params {
                let pi = info.param(id).unwrap_or_else(|| panic!("{}: {} has no {id}", p.name, x.plugin));
                assert!((pi.min..=pi.max).contains(v), "{}: {id} = {v}", p.name);
            }
        }
        if p.kind == PatchKind::Instrument {
            loud.push((p.name.clone(), level(&e)));
        }
    }
    for (name, (db, peak)) in &loud {
        println!("{name}: {db:.1} dB, peak {peak:.2}");
    }
    for (name, (db, peak)) in &loud {
        assert!((-30.0..=-9.0).contains(db) && *peak <= 1.0, "{name}: {db:.1} dB, peak {peak:.2}");
    }
}

#[test]
fn a_user_patch_is_saved_renamed_loaded_keeping_the_regions_undone_and_deleted() {
    let dir = std::env::temp_dir().join(format!("soundcraft-patches-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut e = Engine::default();
    e.set_settings_dir(&dir);
    let a = phrase(&mut e, "Lead");
    e.execute("patch.load", &json!({"name": "Arp Runner", "track": a.0})).unwrap();
    e.execute("patch.save", &json!({"name": "Mine", "category": "Lead", "track": a.0})).unwrap();
    assert!(e.execute("patch.save", &json!({"name": "Mine", "category": "Lead", "track": a.0})).is_err(), "not over another without asking");
    assert!(e.execute("patch.delete", &json!({"name": "Arp Runner"})).is_err(), "factory patches stay");
    e.execute("patch.rename", &json!({"name": "Mine", "to": "Kept", "category": "Keys"})).unwrap();
    let found = e.execute("patch.list", &json!({"query": "kep"})).unwrap();
    assert_eq!(found["patches"], json!([{"name": "Kept", "category": "Keys", "kind": "instrument", "source": "user"}]));

    let b = TrackId(e.execute("track.new", &json!({"name": "B", "kind": "instrument"})).unwrap()["tracks"][0].as_u64().unwrap());
    e.execute("midi.new_clip", &json!({"track": b.0, "start": 0, "length": 1000})).unwrap();
    let held = e.session().track(b).unwrap().clone();
    e.execute("patch.load", &json!({"name": "Kept", "track": b.0})).unwrap();
    let (from, to) = (e.session().track(a).unwrap(), e.session().track(b).unwrap());
    assert_eq!(from.instrument, to.instrument);
    assert_eq!(soundcraft_mix::read_midi_fx(&to.extensions).len(), 1);
    let regions = |t: &soundcraft_model::Track| {
        t.clips().iter().map(|c: &Clip| (c.start, c.length, matches!(c.content, ClipContent::Midi { .. }))).collect::<Vec<_>>()
    };
    assert_eq!(regions(to), regions(&held));
    e.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(e.session().track(b).unwrap(), &held);

    e.execute("patch.delete", &json!({"name": "Kept"})).unwrap();
    assert!(e.execute("patch.load", &json!({"name": "Kept", "track": b.0})).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
