//! The loop library: audio and MIDI files in folders the user chose, indexed by tempo, key and tags.
//!
//! The folders and favorites are kept per user in `loops.json` in the settings folder, and the
//! index, which a scan can rebuild, in `loops-index.json` beside it. Neither is part of a session.
//! Under automation roots ([`crate::file_access`]) only files the caller may read are listed, and
//! the settings folder is not written.
//!
//! A scan only reads file headers and metadata, never on the audio thread. A host can run it on a
//! worker: [`ScanJob`] owns what it needs, and [`ScanJob::run`] stops when its flag is set.

pub mod analyze;
pub mod search;

use crate::{Engine, EngineError, Result};
use analyze::{Analysis, Key, Mode, Source};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub use crate::cmd::loops::{Row, View, clip_length, session_key, view};

/// The folders and favorites, in the settings folder.
pub const CONFIG_FILE: &str = "loops.json";
/// The index, in the settings folder.
pub const INDEX_FILE: &str = "loops-index.json";

pub const MAX_FOLDERS: usize = 64;
/// Most files the index holds.
pub const MAX_ITEMS: usize = 100_000;
/// Most folders deep a scan goes below a library folder.
pub const MAX_DEPTH: usize = 16;
/// Most directory entries one scan looks at.
pub const MAX_ENTRIES: usize = 500_000;
/// New and changed files one scan reads, unless it asks for another number.
pub const DEFAULT_FILES_PER_SCAN: usize = 5_000;
pub const MAX_FILES_PER_SCAN: usize = 20_000;
pub const MAX_FAVORITES: usize = 10_000;
/// A compressed file larger than this is listed by its names alone: opening it may read it all.
const MAX_PROBE_BYTES: u64 = 256 << 20;
/// Larger MIDI files aren't read.
pub const MAX_MIDI_BYTES: u64 = 16 << 20;
const MAX_CONFIG_BYTES: u64 = 8 << 20;
const MAX_INDEX_BYTES: u64 = 256 << 20;
/// Raised when the analysis changes, so that the next scan reads every file again.
const INDEX_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Audio,
    Midi,
}

impl ItemKind {
    /// The kind of the library file at `path`, by its ending; `None` for any other file.
    pub fn of(path: &Path) -> Option<ItemKind> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        if matches!(ext.as_str(), "mid" | "midi") {
            Some(ItemKind::Midi)
        } else {
            craft_audio::DECODE_EXTENSIONS.contains(&ext.as_str()).then_some(ItemKind::Audio)
        }
    }
}

/// One file of the library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub path: String,
    /// The library folder it was found in.
    pub folder: String,
    pub name: String,
    pub kind: ItemKind,
    pub size: u64,
    /// Last change, in nanoseconds since 1970.
    pub mtime: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tempo: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tempo_source: Option<Source>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beats: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<Key>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_source: Option<Source>,
    #[serde(default)]
    pub one_shot: bool,
    #[serde(default)]
    pub instrument: Vec<String>,
    #[serde(default)]
    pub genre: Vec<String>,
    #[serde(default)]
    pub mood: Vec<String>,
    /// The file couldn't be read as what its ending says. Kept so it isn't read again until it
    /// changes; never listed.
    #[serde(default)]
    pub broken: bool,
}

impl Item {
    /// The item as commands give it.
    pub fn to_json(&self, favorite: bool) -> serde_json::Value {
        serde_json::json!({
            "path": self.path,
            "name": self.name,
            "kind": self.kind,
            "duration": self.duration,
            "sample_rate": self.sample_rate,
            "channels": self.channels,
            "tempo": self.tempo,
            "tempo_source": self.tempo_source,
            "beats": self.beats,
            "key": self.key.map(Key::root_name),
            "mode": self.key.and_then(|k| k.mode),
            "key_source": self.key_source,
            "one_shot": self.one_shot,
            "tags": {"instrument": self.instrument, "genre": self.genre, "mood": self.mood},
            "favorite": favorite,
        })
    }

    fn set_analysis(&mut self, a: Analysis) {
        (self.tempo, self.tempo_source) = a.tempo.map_or((None, None), |(t, s)| (Some(t), Some(s)));
        (self.key, self.key_source) = a.key.map_or((None, None), |(k, s)| (Some(k), Some(s)));
        self.beats = a.beats;
        self.one_shot = a.one_shot;
        self.instrument = a.instrument;
        self.genre = a.genre;
        self.mood = a.mood;
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    folders: Vec<String>,
    favorites: BTreeSet<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct IndexFile {
    version: u32,
    items: Vec<Item>,
}

/// The library as this engine holds it.
#[derive(Debug, Default)]
pub struct Library {
    dir: Option<PathBuf>,
    config: Config,
    pub(crate) items: Arc<BTreeMap<String, Item>>,
    loaded: bool,
    /// A change is held only in memory: the saved file must not replace it.
    unsaved: bool,
    /// `loops.json` exists but can't be read: it is never written over.
    broken_config: bool,
    /// Raised by every change to the folders, favorites or index, so a view knows to look again.
    revision: u64,
}

fn read_json<T: serde::de::DeserializeOwned>(file: &Path, limit: u64) -> std::result::Result<Option<T>, ()> {
    // The app's own folder, which automation roots leave out.
    crate::file_access::unconfined(|| match crate::io::file_stamp(file) {
        Ok(None) => Ok(None),
        Ok(Some((size, _))) if size <= limit => {
            let bytes = crate::io::read_file_capped(file, limit).map_err(|_| ())?;
            serde_json::from_slice(&bytes).map(Some).map_err(|e| log::warn!("{}: {e}", file.display()))
        }
        _ => Err(()),
    })
}

/// Written under the caller's file access, so an agent kept to its folders changes no settings.
fn write_json(dir: &Path, name: &str, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(value).map_err(|e| EngineError::Io(e.to_string()))?;
    crate::io::make_dir(dir)?;
    crate::io::replace_file(&dir.join(format!("{name}.{}.tmp", std::process::id())), &dir.join(name), &bytes)
}

impl Library {
    pub(crate) fn new(dir: &Path) -> Library {
        Library { dir: Some(dir.to_path_buf()), ..Library::default() }
    }

    /// Reads the saved library the first time it is needed.
    pub(crate) fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let Some(dir) = self.dir.clone() else { return };
        self.reload_config();
        if let Ok(Some(index)) = read_json::<IndexFile>(&dir.join(INDEX_FILE), MAX_INDEX_BYTES)
            && index.version == INDEX_VERSION
        {
            self.items = Arc::new(index.items.into_iter().take(MAX_ITEMS).map(|i| (i.path.clone(), i)).collect());
        }
    }

    /// Takes the saved folders and favorites again, which another copy of the app may have changed.
    fn reload_config(&mut self) {
        if self.unsaved {
            return;
        }
        let Some(dir) = &self.dir else { return };
        match read_json::<Config>(&dir.join(CONFIG_FILE), MAX_CONFIG_BYTES) {
            Ok(Some(config)) => {
                self.config = config;
                self.config.folders.truncate(MAX_FOLDERS);
                self.broken_config = false;
            }
            Ok(None) => self.broken_config = false,
            Err(()) => self.broken_config = true,
        }
    }

    fn save_config(&mut self) -> Result<()> {
        let saved = match &self.dir {
            None => Err(EngineError::Io("there is no settings folder".into())),
            Some(_) if self.broken_config => Err(EngineError::Io(format!("{CONFIG_FILE} can't be read, so it isn't written over"))),
            Some(dir) => write_json(dir, CONFIG_FILE, &self.config),
        };
        self.unsaved = saved.is_err();
        saved
    }

    fn save_index(&self) -> Result<()> {
        let Some(dir) = &self.dir else { return Err(EngineError::Io("there is no settings folder".into())) };
        #[derive(Serialize)]
        struct Out<'a> {
            version: u32,
            items: Vec<&'a Item>,
        }
        write_json(dir, INDEX_FILE, &Out { version: INDEX_VERSION, items: self.items.values().collect() })
    }

    pub fn folders(&self) -> &[String] {
        &self.config.folders
    }

    pub fn is_favorite(&self, path: &str) -> bool {
        self.config.favorites.contains(path)
    }

    /// Changes the folders or favorites and saves them. `Ok(Err)` is a change in force for this run
    /// that couldn't be saved.
    fn change(&mut self, change: impl FnOnce(&mut Config) -> Result<()>) -> Result<Result<()>> {
        self.load();
        self.reload_config();
        change(&mut self.config)?;
        self.revision += 1;
        Ok(self.save_config())
    }

    /// Adds `folder`, an absolute path the caller may read. Saved as [`Library::change`] says.
    pub(crate) fn add_folder(&mut self, folder: String) -> Result<Result<()>> {
        self.change(|c| {
            if !c.folders.contains(&folder) {
                if c.folders.len() >= MAX_FOLDERS {
                    return Err(EngineError::Io(format!("the loop library holds at most {MAX_FOLDERS} folders")));
                }
                c.folders.push(folder);
            }
            Ok(())
        })
    }

    pub(crate) fn remove_folder(&mut self, folder: &str) -> Result<Result<()>> {
        let saved = self.change(|c| {
            let before = c.folders.len();
            c.folders.retain(|f| f != folder);
            if c.folders.len() == before {
                return Err(EngineError::Io(format!("{folder}: not a folder of the loop library")));
            }
            Ok(())
        })?;
        let left = self.config.folders.clone();
        self.revision += 1;
        let items = Arc::make_mut(&mut self.items);
        items.retain(|path, item| match left.iter().find(|f| Path::new(path).starts_with(f)) {
            Some(f) => {
                item.folder.clone_from(f);
                true
            }
            None => false,
        });
        if let Err(e) = self.save_index() {
            log::warn!("the loop index was not saved: {e}");
        }
        Ok(saved)
    }

    pub(crate) fn set_favorite(&mut self, path: &str, on: bool) -> Result<Result<()>> {
        self.change(|c| {
            if !on {
                c.favorites.remove(path);
            } else if c.favorites.len() < MAX_FAVORITES {
                c.favorites.insert(path.to_string());
            } else {
                return Err(EngineError::Io(format!("at most {MAX_FAVORITES} favorites")));
            }
            Ok(())
        })
    }
}

impl Engine {
    /// The loop library, read from the settings folder when first asked for.
    pub(crate) fn loop_library(&mut self) -> &mut Library {
        self.loops.load();
        &mut self.loops
    }

    /// Changes whenever the loop library's folders, favorites or index do.
    pub fn loop_revision(&mut self) -> u64 {
        self.loop_library().revision
    }

    /// Set to stop a running library scan.
    pub fn loop_scan_cancel(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.loop_cancel)
    }
}

/// Reads one file: its header, its metadata and its names. `folders` are the names above it,
/// nearest first.
pub(crate) fn read_item(path: &Path, folders: &[String], kind: ItemKind, size: u64) -> Item {
    let text = path.to_string_lossy().into_owned();
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut item = Item {
        path: text,
        folder: String::new(),
        name: stem.clone(),
        kind,
        size,
        mtime: 0,
        duration: None,
        sample_rate: None,
        channels: None,
        tempo: None,
        tempo_source: None,
        beats: None,
        key: None,
        key_source: None,
        one_shot: false,
        instrument: Vec::new(),
        genre: Vec::new(),
        mood: Vec::new(),
        broken: false,
    };
    match kind {
        ItemKind::Audio => read_audio(path, &mut item, &stem, folders),
        ItemKind::Midi => read_midi(path, &mut item, &stem, folders),
    }
    item
}

#[cfg(target_arch = "wasm32")]
fn read_audio(_: &Path, item: &mut Item, _: &str, _: &[String]) {
    item.broken = true;
}

#[cfg(not(target_arch = "wasm32"))]
fn read_audio(path: &Path, item: &mut Item, stem: &str, folders: &[String]) {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let Ok(mut file) = crate::io::open_read(path) else {
        item.broken = true;
        return;
    };
    let meta = analyze::read_metadata(&mut file);
    let in_blocks = matches!(ext.as_str(), "wav" | "wave" | "bwf" | "rf64" | "aif" | "aiff" | "aifc" | "flac");
    if in_blocks || item.size <= MAX_PROBE_BYTES {
        use std::io::Seek as _;
        let opened = file.rewind().ok().and_then(|()| craft_audio::Decoder::open(Arc::new(file), Some(&ext), &Default::default()).ok());
        match opened {
            Some(dec) => {
                let info = dec.info();
                item.sample_rate = Some(info.sample_rate);
                item.channels = Some(info.channels);
                item.duration = (dec.length_known() && info.frames > 0).then(|| info.duration_secs());
            }
            None => item.broken = true,
        }
    }
    let length = match (meta.loop_frames, item.sample_rate) {
        (Some(frames), Some(rate)) if rate > 0 => Some(frames as f64 / f64::from(rate)),
        _ => item.duration,
    };
    item.set_analysis(analyze::analyze(stem, folders, &meta, length));
}

/// The notes and settings of a MIDI file, read strictly, or leniently when it is damaged.
pub(crate) fn parse_midi(bytes: &[u8]) -> Result<soundcraft_midi::Smf> {
    let error = |e: soundcraft_midi::MidiError| EngineError::Io(e.to_string());
    match soundcraft_midi::read_smf(bytes) {
        Ok(smf) => Ok(smf),
        Err(_) => {
            let read = soundcraft_midi::read_smf_lenient(bytes).map_err(error)?;
            if read.over_limit {
                return Err(EngineError::Io("the MIDI file is over the event or track limit".into()));
            }
            Ok(read.smf)
        }
    }
}

fn read_midi(path: &Path, item: &mut Item, stem: &str, folders: &[String]) {
    let parsed =
        crate::io::read_file_capped(path, MAX_MIDI_BYTES).ok().filter(|b| b.len() as u64 <= MAX_MIDI_BYTES).and_then(|b| parse_midi(&b).ok());
    let Some(smf) = parsed else {
        item.broken = true;
        return;
    };
    let end = smf.tracks.iter().map(|t| t.sequence.end_tick()).max().unwrap_or(0);
    let beats = (end as f64 / soundcraft_time::TICKS_PER_QUARTER as f64 * 1000.0).round() / 1000.0;
    let meta = analyze::Metadata {
        tempo: smf.tempos.first().map(|t| (t.1 * 100.0).round() / 100.0),
        key: smf.key_sigs.first().map(|&(_, fifths, minor)| {
            let major = i32::from(fifths) * 7;
            if minor { Key::new(major + 9, Some(Mode::Minor)) } else { Key::new(major, Some(Mode::Major)) }
        }),
        beats: (end > 0).then_some(beats),
        ..analyze::Metadata::default()
    };
    item.set_analysis(analyze::analyze(stem, folders, &meta, None));
    // A MIDI file without a tempo has no length in seconds of its own.
    item.duration = item.tempo.zip(item.beats).map(|(t, b)| b * 60.0 / t);
}

/// The names above `path`, nearest first, up to and including the library folder's own.
pub(crate) fn folder_names(path: &Path, root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for dir in path.ancestors().skip(1).take(MAX_DEPTH + 1) {
        out.extend(dir.file_name().map(|n| n.to_string_lossy().into_owned()));
        if dir == root {
            break;
        }
    }
    out
}

fn nanos(t: std::time::SystemTime) -> u64 {
    t.duration_since(std::time::UNIX_EPOCH).ok().and_then(|d| u64::try_from(d.as_nanos()).ok()).unwrap_or(0)
}

/// What one scan did.
#[derive(Debug, Default, Serialize)]
pub struct ScanReport {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub unchanged: usize,
    /// Files that couldn't be read as what their ending says.
    pub failed: usize,
    /// New and changed files left for the next scan.
    pub remaining: usize,
    pub items: usize,
    pub cancelled: bool,
    /// A limit stopped the walk, so not every file was seen.
    pub truncated: bool,
    /// Library folders that couldn't be listed: their files are kept as they were.
    pub unavailable: Vec<String>,
}

/// A scan of the library folders, which owns all it needs so that it can run on any thread.
pub struct ScanJob {
    folders: Vec<String>,
    old: Arc<BTreeMap<String, Item>>,
    roots: Option<Arc<crate::file_access::AutomationRoots>>,
    max_files: usize,
    full: bool,
    /// The library files looked at so far.
    seen: Arc<AtomicUsize>,
}

/// A scan in progress.
#[derive(Default)]
struct Walk {
    items: BTreeMap<String, Item>,
    report: ScanReport,
    /// New and changed files read so far.
    read: usize,
}

/// What [`ScanJob::run`] found, for [`ScanJob::apply`].
pub struct Scanned {
    items: BTreeMap<String, Item>,
    pub report: ScanReport,
}

impl ScanJob {
    /// A scan of `e`'s library, under the caller's file access. It reads at most `max_files` new or
    /// changed files; with `full` it reads every file again.
    pub fn new(e: &mut Engine, max_files: usize, full: bool) -> ScanJob {
        let lib = e.loop_library();
        lib.reload_config();
        ScanJob {
            folders: lib.config.folders.clone(),
            old: Arc::clone(&lib.items),
            roots: crate::file_access::current(),
            max_files: max_files.clamp(1, MAX_FILES_PER_SCAN),
            full,
            seen: Arc::default(),
        }
    }

    /// Counts the library files the scan has looked at, for a host that shows progress.
    pub fn progress(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.seen)
    }

    pub fn run(&self, cancel: &AtomicBool) -> Scanned {
        crate::file_access::confine(self.roots.as_ref(), || self.walk(cancel))
    }

    fn walk(&self, cancel: &AtomicBool) -> Scanned {
        let mut scan = Walk::default();
        let mut entries = 0usize;
        // Folders whose whole tree was listed: only there is a missing file a removed one.
        let mut listed = Vec::new();
        for folder in &self.folders {
            let root = PathBuf::from(folder);
            if crate::io::folder_entries(&root).is_err() {
                scan.report.unavailable.push(folder.clone());
                continue;
            }
            let mut complete = true;
            let mut dirs = vec![(root.clone(), 0usize)];
            while let Some((dir, depth)) = dirs.pop() {
                let Ok(list) = crate::io::folder_entries(&dir) else {
                    complete = false;
                    continue;
                };
                for entry in list {
                    if cancel.load(Ordering::Relaxed) {
                        scan.report.cancelled = true;
                    }
                    entries += 1;
                    if scan.report.cancelled || entries > MAX_ENTRIES || scan.items.len() >= MAX_ITEMS {
                        complete = false;
                        scan.report.truncated |= !scan.report.cancelled;
                        dirs.clear();
                        break;
                    }
                    if entry.name.starts_with('.') {
                        continue;
                    }
                    let path = entry.path;
                    if entry.is_dir {
                        // Linked folders are not followed: they can lead around in a circle.
                        if depth < MAX_DEPTH {
                            dirs.push((path, depth + 1));
                        } else {
                            scan.report.truncated = true;
                        }
                        continue;
                    }
                    let Some(kind) = ItemKind::of(&path) else { continue };
                    self.seen.fetch_add(1, Ordering::Relaxed);
                    self.visit(&mut scan, folder, &root, path, kind);
                }
            }
            if complete {
                listed.push(root);
            }
        }
        let Walk { mut items, mut report, .. } = scan;
        for (path, item) in self.old.iter() {
            if items.contains_key(path) {
                continue;
            }
            let in_library = self.folders.iter().any(|f| Path::new(path).starts_with(f));
            if in_library && !listed.iter().any(|f| Path::new(path).starts_with(f)) && items.len() < MAX_ITEMS {
                items.insert(path.clone(), item.clone());
            } else {
                report.removed += 1;
            }
        }
        report.items = items.values().filter(|i: &&Item| !i.broken).count();
        Scanned { items, report }
    }

    /// Takes one library file into the scan, reading it when it is new or has changed.
    fn visit(&self, scan: &mut Walk, folder: &str, root: &Path, path: PathBuf, kind: ItemKind) {
        // A path that isn't Unicode can't be named in a command.
        let Some(text) = path.to_str().map(str::to_owned) else { return };
        if scan.items.contains_key(&text) {
            return;
        }
        // Refused for a file outside the read roots, such as through a link.
        let Ok(Some((size, modified))) = crate::io::file_stamp(&path) else { return };
        let old = self.old.get(&text);
        let changed = nanos(modified);
        if let Some(old) = old
            && !self.full
            && old.size == size
            && old.mtime == changed
        {
            scan.report.unchanged += 1;
            scan.items.insert(text, Item { folder: folder.to_string(), ..old.clone() });
            return;
        }
        if scan.read >= self.max_files {
            scan.report.remaining += 1;
            // Keep what was known until it is read again.
            if let Some(old) = old {
                scan.items.insert(text, old.clone());
            }
            return;
        }
        scan.read += 1;
        let mut item = read_item(&path, &folder_names(&path, root), kind, size);
        item.mtime = changed;
        item.folder = folder.to_string();
        scan.report.failed += usize::from(item.broken);
        if old.is_some() {
            scan.report.updated += 1;
        } else {
            scan.report.added += 1;
        }
        scan.items.insert(text, item);
    }

    /// Puts the result in `e`'s library and saves the index. `Err` in the second place says why it
    /// is kept for this run only.
    pub fn apply(self, e: &mut Engine, scanned: Scanned) -> (ScanReport, Result<()>) {
        let lib = e.loop_library();
        let Scanned { mut items, report } = scanned;
        // Files the caller may not read were not looked for: they stay.
        if self.roots.is_some() {
            for (path, item) in lib.items.iter() {
                if !items.contains_key(path) && crate::file_access::check_read(path).is_err() {
                    items.insert(path.clone(), item.clone());
                }
            }
        }
        // A folder removed while the scan ran takes its files with it.
        items.retain(|path, _| lib.config.folders.iter().any(|f| Path::new(path).starts_with(f)));
        lib.items = Arc::new(items);
        lib.revision += 1;
        // Saved under the scan's own file access: an agent's scan writes no settings.
        let saved = crate::file_access::confine(self.roots.as_ref(), || lib.save_index());
        (report, saved)
    }
}
