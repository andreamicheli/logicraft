//! What is printed on the keys of this computer's keyboard. The system is asked for the name of its keyboard layout, and a
//! table says what the common ones print; what a key is seen to type, anywhere in the program, counts more. A key nothing
//! is known about has the name it has on a US keyboard.

use super::{ACTIONS, NOTES};
use egui::Key;
use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// The letters and signs the layouts print differently, by their place, in the order of the strings in [`LAYOUTS`].
const PLACES: [Key; 23] = [
    Key::A,
    Key::W,
    Key::S,
    Key::E,
    Key::D,
    Key::F,
    Key::T,
    Key::G,
    Key::Y,
    Key::H,
    Key::U,
    Key::J,
    Key::K,
    Key::O,
    Key::L,
    Key::P,
    Key::Semicolon,
    Key::Quote,
    Key::Z,
    Key::X,
    Key::C,
    Key::V,
    Key::B,
];

/// How the systems name layouts (the start of the name, in small letters, with spaces and dashes left out; Linux's short
/// names whole), and what those print on [`PLACES`]. The first that fits counts.
const LAYOUTS: &[(&[&str], &[&str], &str)] = &[
    (&["dvorak"], &["dvorak"], "A,O.EUYIFDGHTRNLS-;QJKX"),
    (&["colemak"], &["colemak"], "AWRFSTGDJHLNEYI;O'ZXCVB"),
    (&["italian"], &["it"], "AWSEDFTGYHUJKOLPÒÀZXCVB"),
    (&["swissfrench"], &[], "AWSEDFTGZHUJKOLPÉÀYXCVB"),
    (&["german", "austrian", "swissgerman"], &["de", "at", "ch"], "AWSEDFTGZHUJKOLPÖÄYXCVB"),
    (&["french", "belgian"], &["fr", "be"], "QZSEDFTGYHUJKOLPMÙWXCVB"),
    (&["spanish"], &["es"], "AWSEDFTGYHUJKOLPÑ´ZXCVB"),
    (&["brazilian"], &["br"], "AWSEDFTGYHUJKOLPÇ~ZXCVB"),
    (&["portuguese"], &["pt"], "AWSEDFTGYHUJKOLPÇºZXCVB"),
    (&["swedish", "finnish"], &["se", "fi"], "AWSEDFTGYHUJKOLPÖÄZXCVB"),
    (&["norwegian"], &["no"], "AWSEDFTGYHUJKOLPØÆZXCVB"),
    (&["danish"], &["dk"], "AWSEDFTGYHUJKOLPÆØZXCVB"),
];

#[derive(Debug, Default)]
pub struct KeyNames {
    /// What the keys were seen to type.
    learned: BTreeMap<Key, String>,
    /// The layout the system named, as it named it.
    layout: Option<String>,
    asked: Option<Receiver<Option<String>>>,
    /// The window was open in the last frame.
    shown: bool,
}

impl Clone for KeyNames {
    fn clone(&self) -> Self {
        Self { learned: self.learned.clone(), layout: self.layout.clone(), asked: None, shown: false }
    }
}

impl PartialEq for KeyNames {
    fn eq(&self, other: &Self) -> bool {
        (&self.learned, &self.layout) == (&other.learned, &other.layout)
    }
}

impl KeyNames {
    /// What is printed on the key at the place `key`.
    pub(super) fn name(&self, key: Key) -> String {
        if let Some(typed) = self.learned.get(&key) {
            return typed.clone();
        }
        self.layout.as_deref().and_then(|l| printed(l, key)).map_or_else(|| us(key), String::from)
    }

    /// Learns from the keys pressed in this frame and the text they typed.
    pub(super) fn learn(&mut self, events: &[egui::Event]) {
        let mut last = None;
        for event in events {
            match event {
                egui::Event::Key { key, physical_key, pressed: true, modifiers, .. } => {
                    let at = physical_key.unwrap_or(*key);
                    last = Some(at).filter(|at| !modifiers.any() && (NOTES.contains(at) || ACTIONS.iter().any(|a| a.0 == *at)));
                }
                egui::Event::Text(typed) => {
                    let one = typed.chars().count() == 1 && !typed.chars().all(char::is_whitespace);
                    if let Some(at) = last.take().filter(|_| one) {
                        self.learned.insert(at, typed.to_uppercase());
                    }
                }
                _ => last = None,
            }
        }
    }

    /// The window is shown or not: when it opens, and when the program comes to the front with it, the system is asked.
    pub(super) fn show(&mut self, ctx: &egui::Context, open: bool) {
        let front = || ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true))));
        if open && self.asked.is_none() && (!self.shown || front()) {
            self.ask(ctx);
        }
        self.shown = open;
    }

    /// Asks the system which layout is chosen, on a thread of its own: it takes another program to know.
    fn ask(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let work = move || {
            let _ = tx.send(chosen());
            ctx.request_repaint();
        };
        if !cfg!(target_arch = "wasm32") && std::thread::Builder::new().name("keyboard-layout".into()).spawn(work).is_ok() {
            self.asked = Some(rx);
        }
    }

    /// Takes in the answer, once it is there.
    pub(super) fn settle(&mut self) {
        let Some(answer) = &self.asked else { return };
        match answer.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(Some(layout)) => self.found(layout),
            Ok(None) | Err(TryRecvError::Disconnected) => {}
        }
        self.asked = None;
    }

    fn found(&mut self, layout: String) {
        // What the keys typed was with the layout before.
        if self.layout.as_ref().is_some_and(|was| *was != layout) {
            self.learned.clear();
        }
        self.layout = Some(layout);
    }
}

fn us(key: Key) -> String {
    if key == Key::Quote { "'".to_owned() } else { key.symbol_or_name().to_owned() }
}

/// What the layout called `name` prints on `key`; `None` when it isn't in the table.
fn printed(name: &str, key: Key) -> Option<char> {
    let plain: String = name.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    let known = |(names, short, _): &&(&[&str], &[&str], &str)| names.iter().any(|n| plain.starts_with(n)) || short.contains(&plain.as_str());
    let (.., keys) = LAYOUTS.iter().find(known)?;
    keys.chars().nth(PLACES.iter().position(|k| *k == key)?)
}

/// The output of a program that is part of the system.
#[cfg(not(target_arch = "wasm32"))]
fn output(program: &str, args: &[&str]) -> Option<String> {
    let done = std::process::Command::new(program).args(args).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
    done.status.success().then(|| String::from_utf8_lossy(&done.stdout).into_owned())
}

/// The name of the layout chosen now, as the system gives it.
#[cfg(target_os = "macos")]
fn chosen() -> Option<String> {
    mac_layout(&output("/usr/bin/defaults", &["read", "com.apple.HIToolbox", "AppleSelectedInputSources"])?)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn chosen() -> Option<String> {
    x_layout(&output("setxkbmap", &["-query"])?)
}

#[cfg(not(unix))]
fn chosen() -> Option<String> {
    None
}

/// The layout in what macOS prints of the input sources that are chosen, such as `"KeyboardLayout Name" = "Italian - Pro";`.
#[cfg(any(target_os = "macos", test))]
fn mac_layout(told: &str) -> Option<String> {
    let line = told.lines().find_map(|l| l.trim().strip_prefix("\"KeyboardLayout Name\" = "))?;
    Some(line.trim_end_matches(';').trim_matches('"').to_owned())
}

/// The first layout in what `setxkbmap -query` prints, or its variant when that is a layout of its own.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn x_layout(told: &str) -> Option<String> {
    let first = |what: &str| {
        let line = told.lines().find_map(|l| l.strip_prefix(what))?;
        line.split(',').next().map(|l| l.trim().to_owned()).filter(|l| !l.is_empty())
    };
    first("variant:").filter(|v| v.starts_with("dvorak") || v.starts_with("colemak")).or_else(|| first("layout:"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(layout: Option<String>) -> KeyNames {
        KeyNames { layout, ..Default::default() }
    }

    #[test]
    fn keys_are_named_as_the_layout_prints_them() {
        let last = |names: &KeyNames| [Key::A, Key::Y, Key::Semicolon, Key::Quote].map(|k| names.name(k)).concat();
        let mac = "(\n        {\n        InputSourceKind = \"Keyboard Layout\";\n        \"KeyboardLayout ID\" = 223;\n        \"KeyboardLayout Name\" = \"Italian - Pro\";\n    }\n)\n";
        assert_eq!(last(&told(mac_layout(mac))), "AYÒÀ");
        assert_eq!(last(&told(x_layout("rules:      evdev\nmodel:      pc105\nlayout:     de,us\n"))), "AZÖÄ");
        assert_eq!(last(&told(None)), "AY;'");
        assert_eq!(last(&told(Some("Klingon".into()))), "AY;'", "one that isn't known has US names");
        assert!(LAYOUTS.iter().all(|(.., keys)| keys.chars().count() == PLACES.len()));
    }

    #[test]
    fn what_a_key_types_counts_more_until_the_layout_changes() {
        let mut names = told(Some("U.S.".into()));
        let key = |at| egui::Event::Key { key: at, physical_key: Some(at), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        names.learn(&[key(Key::Semicolon), egui::Event::Text("ò".into())]);
        assert_eq!([names.name(Key::Semicolon), names.name(Key::Quote)], ["Ò", "'"]);
        names.found("French".into());
        assert_eq!([names.name(Key::Semicolon), names.name(Key::A)], ["M", "Q"]);
    }
}
