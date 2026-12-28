//! Audio files a session is missing, brought back from where a person says they are: one file, or a folder that is
//! searched for their names.
//!
//! A file is only taken when it is as long and wide as the audio the session used, and a recording linked in place only
//! when it is that recording. Bringing audio back is no edit: every version of the session Undo and Redo hold gets it too.

use super::session::{linked, open_for_relink};
use super::{file_found, folder_entries, folder_found};
use crate::{Engine, EngineError, Result, file_access};
use serde_json::{Value, json};
use soundcraft_model::{Session, Source, SourceAudio, SourceId};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Folders inside folders a search goes into.
const DEEPEST: usize = 32;
/// Files and folders a search looks at before it stops, and says so.
const MOST_ENTRIES: usize = 500_000;
/// Files of the same name it opens for one missing file.
const MOST_TRIED: usize = 32;

/// The audio files `s` names and doesn't have.
pub fn missing_sources(s: &Session) -> impl Iterator<Item = &Source> {
    s.sources.iter().filter(|src| !s.pool.contains(src.id))
}

/// Looks for missing audio at a path. It borrows nothing and reads whole files: an app runs it off the UI thread and gives
/// the result to [`Engine::offer_relink`].
pub struct Relink {
    path: PathBuf,
    rate: u32,
    missing: Vec<Source>,
    /// Those a sampler or a reverb plays, which need the whole audio in memory.
    samples: std::collections::HashSet<SourceId>,
    roots: Option<Arc<file_access::AutomationRoots>>,
}

type Found = std::result::Result<(PathBuf, Option<[u8; 32]>, Arc<SourceAudio>), String>;

/// What a [`Relink`] found.
pub struct Relinked {
    rate: u32,
    found: Vec<(Source, Found)>,
    /// The folder holds more than a search looks at.
    cut_short: bool,
}

impl Relink {
    /// Looks at `path`, a file or a folder, for the missing source `only`, or for all of them.
    pub fn new(e: &Engine, path: &Path, only: Option<SourceId>) -> Result<Self> {
        let s = e.session();
        let missing: Vec<_> = missing_sources(s).filter(|src| only.is_none_or(|id| id == src.id)).cloned().collect();
        if missing.is_empty() {
            let why = if only.is_some() { "the session has no such missing audio file" } else { "the session is missing no audio files" };
            return Err(EngineError::Io(why.into()));
        }
        let samples = std::iter::once(s).chain(e.kept_docs()).flat_map(|doc| doc.tracks.iter()).flat_map(crate::plugin_sources).collect();
        Ok(Self { path: path.to_path_buf(), rate: s.sample_rate.hz(), missing, samples, roots: file_access::current() })
    }

    /// Runs it. `cancelled` is asked often; an ended search changes nothing.
    pub fn run(self, mut cancelled: impl FnMut() -> bool) -> Result<Relinked> {
        let roots = self.roots.clone();
        file_access::confine(roots.as_ref(), || self.look(&mut cancelled))
    }

    fn look(self, cancelled: &mut dyn FnMut() -> bool) -> Result<Relinked> {
        file_access::check_read(&self.path).map_err(EngineError::Io)?;
        let folder = folder_found(&self.path);
        if !folder && !file_found(&self.path) {
            return Err(EngineError::Io(format!("{}: no such file or folder", self.path.display())));
        }
        let (mut files, mut cut_short) = (HashMap::new(), false);
        if folder {
            let names = self.missing.iter().filter_map(|src| file_name(&src.path)).map(|name| (name, Vec::new())).collect();
            (files, cut_short) = search(&self.path, names, cancelled)?;
        } else if self.missing.len() > 1 {
            return Err(EngineError::Io("say which missing audio file this is (`source`), or give a folder to search".into()));
        }
        let mut found = Vec::new();
        for src in &self.missing {
            if cancelled() {
                return Err(EngineError::Io("cancelled".into()));
            }
            let result = if folder {
                self.choose(src, file_name(&src.path).and_then(|name| files.get(&name)).map_or(&[][..], Vec::as_slice))
            } else {
                self.open(src, &self.path)
            };
            found.push((src.clone(), result));
        }
        Ok(Relinked { rate: self.rate, found, cut_short })
    }

    fn open(&self, src: &Source, path: &Path) -> Found {
        open_for_relink(src, path, self.rate, self.samples.contains(&src.id)).map(|(digest, audio)| (path.to_path_buf(), digest, audio))
    }

    /// The file among `named` that `src` was. With several that would fit, the one whose folders are named most like
    /// the saved ones; when that doesn't tell them apart, none: a wrong take would sound as if it were the right one.
    fn choose(&self, src: &Source, named: &[PathBuf]) -> Found {
        let mut best: Option<(usize, usize, _)> = None;
        let mut why = None;
        for path in named.iter().take(MOST_TRIED) {
            match self.open(src, path) {
                Ok(found) => {
                    let alike = same_folders(&src.path, path);
                    match &mut best {
                        Some((most, count, _)) if *most == alike => *count += 1,
                        Some((most, ..)) if *most > alike => {}
                        _ => best = Some((alike, 1, found)),
                    }
                }
                Err(err) => why = Some(err),
            }
        }
        match best {
            Some((_, 1, found)) => Ok(found),
            Some((_, count, _)) => Err(format!("{count} files of this name fit: choose one of them")),
            None => Err(why.unwrap_or_else(|| "no file of this name in the folder".into())),
        }
    }
}

/// The last name in a stored path, written on any system, as it is compared.
fn file_name(path: &str) -> Option<String> {
    path.rsplit(['/', '\\']).next().filter(|name| !name.is_empty()).map(str::to_lowercase)
}

/// How many folders right above the file have the same names in both paths.
fn same_folders(stored: &str, path: &Path) -> usize {
    let here = path.to_string_lossy();
    let folders = |p: &str| p.rsplit(['/', '\\']).skip(1).map(str::to_lowercase).collect::<Vec<_>>();
    folders(stored).iter().zip(folders(&here)).take_while(|(a, b)| **a == *b).count()
}

/// Fills in where the files `names` are in `folder` and the folders in it. Links to folders are not followed. True when
/// there was more to look at.
fn search(
    folder: &Path,
    mut names: HashMap<String, Vec<PathBuf>>,
    cancelled: &mut dyn FnMut() -> bool,
) -> Result<(HashMap<String, Vec<PathBuf>>, bool)> {
    let mut folders = vec![(folder.to_path_buf(), 0)];
    let (mut seen, mut cut_short) = (0, false);
    while let Some((dir, depth)) = folders.pop() {
        // One that can't be read holds nothing this can find.
        let Ok(entries) = folder_entries(&dir) else { continue };
        for entry in entries {
            if cancelled() {
                return Err(EngineError::Io("cancelled".into()));
            }
            seen += 1;
            if seen > MOST_ENTRIES {
                return Ok((names, true));
            }
            if entry.is_dir {
                if depth < DEEPEST {
                    folders.push((entry.path, depth + 1));
                } else {
                    cut_short = true;
                }
            } else if let Some(at) = names.get_mut(&entry.name.to_lowercase()) {
                at.push(entry.path);
            }
        }
    }
    names.values_mut().for_each(|paths| paths.sort());
    Ok((names, cut_short))
}

impl Relinked {
    /// Brings what was found into `e`'s session, which may have been edited since: only a source still missing the same
    /// file changes. Returns what `media.relink` answers.
    pub(crate) fn apply(self, e: &mut Engine) -> Value {
        let found: HashMap<SourceId, _> = self.found.iter().filter_map(|(src, f)| Some((src.id, (src, f.as_ref().ok()?)))).collect();
        let waiting = |s: &Session, now: &Source| {
            let (src, found) = found.get(&now.id)?;
            let same = s.sample_rate.hz() == self.rate
                && !s.pool.contains(now.id)
                && now.path == src.path
                && (now.sample_rate, now.frames, now.channels) == (src.sample_rate, src.frames, src.channels);
            same.then_some(*found)
        };
        let online: Vec<_> = e.session().sources.iter().filter(|src| waiting(e.session(), src).is_some()).map(|src| src.id).collect();
        if !online.is_empty() {
            e.update_media(
                |s| s.sources.iter().any(|src| waiting(s, src).is_some()),
                |s| {
                    for i in 0..s.sources.len() {
                        let Some((id, (path, digest, audio))) = s.sources.get(i).and_then(|src| Some((src.id, waiting(s, src)?))) else { continue };
                        s.pool.insert(id, Arc::clone(audio));
                        // Audio of the session's own is written into its folder by the next save. A linked file stays where it is.
                        if let Some(src) = s.sources.get_mut(i).filter(|src| linked(src)) {
                            if let Some(path) = path.to_str() {
                                path.clone_into(&mut src.path);
                            }
                            src.reference.digest = src.reference.digest.or(*digest);
                            src.reference.location = Some(Ok(path.clone()));
                        }
                    }
                },
            );
            e.needs_saving();
        }
        let failed: Vec<_> =
            self.found.iter().filter_map(|(src, f)| Some(json!({"source": src.id, "name": src.name, "why": f.as_ref().err()?}))).collect();
        let mut out = json!({"brought_online": online, "failed": failed, "still_missing": missing_sources(e.session()).count()});
        if self.cut_short {
            out["cut_short"] = json!(true);
        }
        out
    }
}
