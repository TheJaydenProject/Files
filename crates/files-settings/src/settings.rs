use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use toml_edit::Item;

use crate::config::{Config, ConnectionConfig, Favourite, KeyBinding};
use crate::paths::DataDir;
use crate::schema::SCHEMA_URL;
use crate::store::{EditError, SettingsProblem, TomlStore, read_text};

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
    /// Keys the file has that Files doesn't know; never blocking.
    notes: Vec<SettingsProblem>,
    /// Hash of the file text last applied, reported or saved. A reload that reads the
    /// same text does nothing, which is how Files ignores its own writes. None after a
    /// read failed, so putting back identical text still clears the problem.
    seen: Option<u64>,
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
            notes: Vec::new(),
            seen: None,
        };
        match read_text(&path) {
            Ok(text) => {
                let text = text.unwrap_or_default();
                inner.seen = Some(hash(&text));
                match TomlStore::parse(&path, &text).and_then(|s| s.typed_with_notes::<Config>()) {
                    Ok((config, notes)) => {
                        inner.config = Arc::new(config);
                        inner.notes = notes;
                    }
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

    /// Keys in config.toml that Files doesn't know, each with its line and column.
    pub fn notes(&self) -> Vec<SettingsProblem> {
        self.lock().notes.clone()
    }

    /// Edits the file as it is on disk now, under the same lock as every save, so a
    /// hand edit made a moment ago and another Files process's change are both kept.
    /// Refuses while that file is broken: Files never overwrites a file it couldn't
    /// parse (DESIGN 10). The edited document must still type-check before it is saved.
    pub fn set_config(&self, dotted_key: &str, value: Item) -> Result<Arc<Config>, EditError> {
        self.set_configs(vec![(dotted_key, value)])
    }

    /// Writes the `[[favourite]]` entries, in this order; none removes them all.
    pub fn set_favourites(&self, favourites: &[Favourite]) -> Result<Arc<Config>, EditError> {
        let mut entries = toml_edit::ArrayOfTables::new();
        for favourite in favourites {
            let mut table = toml_edit::Table::new();
            table.insert("name", toml_edit::value(favourite.name.as_str()));
            table.insert("place", toml_edit::value(favourite.place.as_str()));
            entries.push(table);
        }
        self.set_configs(vec![("favourite", Item::ArrayOfTables(entries))])
    }

    /// Saves one `[[connection]]` in place: the entry with its id is changed field by
    /// field (its other keys and its comments stay), or it's added at the end; every
    /// other entry is left exactly as written.
    pub fn save_connection(&self, entry: &ConnectionConfig) -> Result<Arc<Config>, EditError> {
        self.edit_config(|store| {
            let not_a_list = store.problem_here("`connection` isn't a list of tables".into());
            let doc = store.doc_mut();
            let item = doc
                .entry("connection")
                .or_insert(Item::ArrayOfTables(toml_edit::ArrayOfTables::new()));
            let Some(list) = item.as_array_of_tables_mut() else {
                return Err(not_a_list);
            };
            let at = list
                .iter()
                .position(|t| t.get("id").and_then(Item::as_str) == Some(entry.id.as_str()));
            let table = match at {
                Some(at) => list.get_mut(at),
                None => {
                    list.push(toml_edit::Table::new());
                    let last = list.len() - 1;
                    list.get_mut(last)
                }
            };
            let Some(table) = table else {
                return Err(not_a_list);
            };
            for (key, text) in [
                ("id", &entry.id),
                ("kind", &entry.kind),
                ("name", &entry.name),
                ("host", &entry.host),
                ("user", &entry.user),
            ] {
                if text.is_empty() {
                    table.remove(key);
                } else {
                    table.insert(key, toml_edit::value(text.as_str()));
                }
            }
            match entry.port {
                Some(port) => {
                    table.insert("port", toml_edit::value(i64::from(port)));
                }
                None => {
                    table.remove("port");
                }
            }
            match &entry.path {
                Some(path) => {
                    table.insert("path", toml_edit::value(path.as_str()));
                }
                None => {
                    table.remove("path");
                }
            }
            if entry.options.is_empty() {
                table.remove("options");
            } else {
                let mut options = toml_edit::InlineTable::new();
                for (name, value) in &entry.options {
                    options.insert(name, value.as_str().into());
                }
                table.insert("options", toml_edit::value(options));
            }
            Ok(())
        })
    }

    /// Removes the `[[connection]]` with `id` and nothing else.
    pub fn remove_connection(&self, id: &str) -> Result<Arc<Config>, EditError> {
        self.edit_config(|store| {
            if let Some(list) = store
                .doc_mut()
                .get_mut("connection")
                .and_then(Item::as_array_of_tables_mut)
            {
                list.retain(|t| t.get("id").and_then(Item::as_str) != Some(id));
            }
            Ok(())
        })
    }

    /// Several settings in one save, as `set_config` changes one: none or all of them.
    pub fn set_configs(&self, changes: Vec<(&str, Item)>) -> Result<Arc<Config>, EditError> {
        self.edit_config(|store| {
            for (dotted_key, value) in changes {
                store.set(dotted_key, value)?;
            }
            Ok(())
        })
    }

    /// Writes one `[keys]` line (DESIGN 7.6), or removes it for None, keeping the rest of
    /// the file. The Keyboard shortcuts page writes this table and nothing else.
    pub fn set_key(
        &self,
        command_id: &str,
        binding: Option<&KeyBinding>,
    ) -> Result<Arc<Config>, EditError> {
        // Command ids have dots, so the id is a quoted key: keys."ops.duplicate".
        let key = format!("keys.{}", toml_edit::Key::new(command_id).display_repr());
        self.edit_config(|store| {
            match binding {
                Some(KeyBinding::Add(keys)) => store.set(&key, toml_edit::value(keys.as_str()))?,
                Some(KeyBinding::Replace(list)) => {
                    let array: toml_edit::Array = list.iter().map(String::as_str).collect();
                    store.set(&key, toml_edit::value(array))?;
                }
                None => store.remove(&key),
            }
            Ok(())
        })
    }

    /// Edits the file under the lock, as every save does, and keeps what it saved.
    fn edit_config(
        &self,
        change: impl FnOnce(&mut TomlStore) -> Result<(), SettingsProblem>,
    ) -> Result<Arc<Config>, EditError> {
        let path = self.dir.config();
        let mut inner = self.lock();
        let ((config, notes), text) = TomlStore::edit(&path, |store| {
            store.typed::<Config>()?;
            // A file Files starts names its schema first, so an editor that reads TOML
            // schemas completes setting names; a file the person wrote is left as it is.
            let is_new = store.text().trim().is_empty();
            change(store)?;
            if is_new {
                store.put_first(&format!("#:schema {SCHEMA_URL}"))?;
            }
            store.typed_with_notes::<Config>()
        })?;
        let config = Arc::new(config);
        inner.seen = Some(hash(&text));
        inner.problem = None;
        inner.notes = notes;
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
            Err(problem) => {
                inner.seen = None;
                return inner.report(problem);
            }
        };
        let seen = hash(&text);
        if inner.seen == Some(seen) {
            return Vec::new();
        }
        inner.seen = Some(seen);
        match TomlStore::parse(&path, &text).and_then(|s| s.typed_with_notes::<Config>()) {
            Ok((config, notes)) => {
                let mut events = Vec::new();
                inner.notes = notes;
                if inner.problem.take().is_some() {
                    events.push(SettingsEvent::ProblemCleared);
                }
                let config = Arc::new(config);
                inner.config = config.clone();
                events.push(SettingsEvent::Changed(config));
                events
            }
            Err(problem) => {
                // Positions in the broken text would point at the wrong lines.
                inner.notes.clear();
                inner.report(problem)
            }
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
