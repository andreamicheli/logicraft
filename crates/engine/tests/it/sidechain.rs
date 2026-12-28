use serde_json::{Value, json};
use soundcraft_engine::Engine;

fn run(e: &mut Engine, id: &str, p: Value) -> Value {
    e.execute(id, &p).unwrap_or_else(|err| panic!("{id}: {err}"))
}

fn source(e: &mut Engine, track: &str) -> Value {
    run(e, "plugin.sidechain.get", json!({"track": track, "slot": 0}))["source"].clone()
}

#[test]
fn duck_from_keys_a_compressor_and_the_key_survives_edits_sanely() {
    let mut e = Engine::new(soundcraft_model::Session::default());
    run(&mut e, "track.new", json!({"name": "Kick"}));
    run(&mut e, "track.new", json!({"name": "Bass"}));
    run(&mut e, "track.duck_from", json!({"track": "Bass", "source": "Kick"}));
    let got = run(&mut e, "plugin.sidechain.get", json!({"track": "Bass", "slot": "a"}));
    assert_eq!((got["plugin"].as_str(), got["supported"].as_bool(), got["tap"].as_str()), (Some("compressor"), Some(true), Some("pre")));
    assert_eq!(source(&mut e, "Bass")["name"], "Kick");

    // A side chain back to the bass would feed into itself; a plugin without a key input takes none.
    run(&mut e, "mix.insert", json!({"track": "Kick", "plugin": "compressor"}));
    let err = e.execute("plugin.sidechain.set", &json!({"track": "Kick", "slot": 0, "source": "Bass"})).unwrap_err().to_string();
    assert!(err.contains("feed back"), "{err}");
    run(&mut e, "mix.insert", json!({"track": "Kick", "plugin": "eq_7band", "slot": "b"}));
    assert!(e.execute("plugin.sidechain.set", &json!({"track": "Kick", "slot": "b", "source": "input:In 1"})).is_err());

    // A copy of the keyed track listens to the same source.
    run(&mut e, "track.duplicate", json!({"tracks": ["Bass"]}));
    let copy = e.session().tracks.iter().find(|t| t.name != "Bass" && t.name != "Kick").map(|t| t.name.clone()).unwrap();
    assert_eq!(source(&mut e, &copy)["name"], "Kick");

    // With the source gone the plugin listens to itself; undo brings the key back.
    run(&mut e, "track.delete", json!({"tracks": ["Kick"]}));
    assert!(source(&mut e, "Bass").is_null());
    run(&mut e, "edit.undo", json!({}));
    assert_eq!(source(&mut e, "Bass")["name"], "Kick");
}
