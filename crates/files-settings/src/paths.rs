use std::io;
use std::path::{Path, PathBuf};

/// Must match `identifier` in tauri.conf.json: Tauri names the WebView2 profile folder after
/// it, and the cache sits in that same folder so one uninstall step removes both.
pub const APP_ID: &str = "io.github.thejaydenproject.files";

/// Where Files keeps things (DESIGN 8.1, D-30): the data folder holds what you would lose,
/// the cache folder holds what Files can rebuild.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDir {
    root: PathBuf,
    cache: PathBuf,
}

impl DataDir {
    /// Resolves the folder from the real environment.
    pub fn resolve() -> io::Result<DataDir> {
        Self::resolve_with(|key| std::env::var(key).ok())
    }

    /// `FILES_HOME` when it is set and not blank, otherwise `%USERPROFILE%\.files`.
    /// `FILES_HOME` keeps the cache inside it; otherwise the cache goes to
    /// `%LOCALAPPDATA%\<APP_ID>\cache`.
    /// The lookup is a parameter because Rust 2024 makes `std::env::set_var` unsafe,
    /// so tests can't change the real environment.
    pub fn resolve_with(env: impl Fn(&str) -> Option<String>) -> io::Result<DataDir> {
        let non_blank = |key: &str| {
            env(key)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        if let Some(home) = non_blank("FILES_HOME") {
            // A relative value would follow whatever folder Files was started from.
            return Ok(Self::at(std::path::absolute(home)?));
        }
        let Some(profile) = non_blank("USERPROFILE") else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "USERPROFILE is not set, so there is no home folder; set FILES_HOME to choose the data folder",
            ));
        };
        let root = Path::new(&profile).join(".files");
        let cache = match non_blank("LOCALAPPDATA") {
            Some(local) => Path::new(&local).join(APP_ID).join("cache"),
            // Windows sets it in every sign-in session; a missing cache location is no
            // reason to refuse to start.
            None => root.join("cache"),
        };
        Ok(DataDir { root, cache })
    }

    pub fn at(root: impl Into<PathBuf>) -> DataDir {
        let root = root.into();
        let cache = root.join("cache");
        DataDir { root, cache }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn config(&self) -> PathBuf {
        self.root.join("config.toml")
    }

    pub fn state(&self) -> PathBuf {
        self.root.join("state.toml")
    }

    pub fn reading(&self) -> PathBuf {
        self.root.join("reading.toml")
    }

    /// This PC's Link identity (DESIGN 8.1, 7.9).
    pub fn link_key(&self) -> PathBuf {
        self.root.join("link.key")
    }

    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }

    /// Crash reports and minidumps (DESIGN 8.1, B-22).
    pub fn crashes(&self) -> PathBuf {
        self.root.join("crashes")
    }

    pub fn cache(&self) -> PathBuf {
        self.cache.clone()
    }
}
