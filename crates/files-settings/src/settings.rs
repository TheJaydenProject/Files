use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use toml_edit::Item;

use crate::config::Config;
use crate::paths::DataDir;
use crate::store::{SettingsProblem, TomlStore, read_text};

/// What a reload of `config.toml` found.
#[derive(Debug, Clone)]
pub enum SettingsEvent {
    Changed(Arc<Config>),
    Problem(SettingsProblem),
    ProblemCleared,
}

/// The live preferences: loaded once, edited through `set_config`, and reloaded when
/// `config.toml` changes on disk (DESIGN 8.2, 10, B-5).
pub struct Settings {
    dir: DataDir,
    inner: Mutex<Inner>,
}

struct Inner {
    config: Arc<Config>,
    problem: Option<SettingsProblem>,
    /// Hash of the file text last applied, reported or saved. A reload that reads the
    /// same text does nothing, which is how Files ignores its own writes.
    seen: u64,
}

impl Inner {
    fn report(&mut self, problem: SettingsProblem) -> Vec<SettingsEvent> {
        if self.problem.as_ref() == Some(&problem) {
            return Vec::new();
        }
        self.problem = Some(problem.clone());
        vec![SettingsEvent::Problem(problem)]
    }
}

impl Settings {
    /// Never fails: a missing file gives defaults, a broken one is recorded as a
    /// problem and defaults are used until it is fixed.
    pub fn load(dir: DataDir) -> Settings {
        let path = dir.config();
        let mut inner = Inner {
            config: Arc::new(Config::default()),
            problem: None,
            seen: 0,
        };
        match read_text(&path) {
            Ok(text) => {
                let text = text.unwrap_or_default();
                inner.seen = hash(&text);
                match TomlStore::parse(&path, &text).and_then(|s| s.typed::<Config>()) {
                    Ok(config) => inner.config = Arc::new(config),
                    Err(problem) => inner.problem = Some(problem),
                }
            }
            Err(problem) => inner.problem = Some(problem),
        }
        Settings {
            dir,
            inner: Mutex::new(inner),
        }
    }

    pub fn dir(&self) -> &DataDir {
        &self.dir
    }

    pub fn config(&self) -> Arc<Config> {
        self.lock().config.clone()
    }

    pub fn problems(&self) -> Vec<SettingsProblem> {
        self.lock().problem.iter().cloned().collect()
    }

    /// Edits the file as it is on disk now, so a hand edit made a moment ago is kept,
    /// and refuses while that file is broken: Files never overwrites a file it couldn't
    /// parse (DESIGN 10). The edited document must still type-check before it is saved.
    pub fn set_config(
        &self,
        dotted_key: &str,
        value: Item,
    ) -> Result<Arc<Config>, SettingsProblem> {
        let path = self.dir.config();
        let mut inner = self.lock();
        let mut store = TomlStore::open(&path)?;
        store.typed::<Config>()?;
        store.set(dotted_key, value)?;
        let config = Arc::new(store.typed::<Config>()?);
        store
            .save()
            .map_err(|e| SettingsProblem::whole_file(&path, format!("couldn't save: {e}")))?;
        inner.seen = hash(&store.text());
        inner.problem = None;
        inner.config = config.clone();
        Ok(config)
    }

    /// Re-reads `config.toml` after the watcher saw it change and returns what to
    /// announce: nothing when the text is unchanged (including Files' own saves).
    pub(crate) fn reload(&self) -> Vec<SettingsEvent> {
        let path = self.dir.config();
        let mut inner = self.lock();
        let text = match read_text(&path) {
            Ok(text) => text.unwrap_or_default(),
            Err(problem) => return inner.report(problem),
        };
        let seen = hash(&text);
        if seen == inner.seen {
            return Vec::new();
        }
        inner.seen = seen;
        match TomlStore::parse(&path, &text).and_then(|s| s.typed::<Config>()) {
            Ok(config) => {
                let mut events = Vec::new();
                if inner.problem.take().is_some() {
                    events.push(SettingsEvent::ProblemCleared);
                }
                let config = Arc::new(config);
                inner.config = config.clone();
                events.push(SettingsEvent::Changed(config));
                events
            }
            Err(problem) => inner.report(problem),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}
