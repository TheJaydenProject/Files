use std::io;
use std::path::{Path, PathBuf};

/// The one folder that holds everything Files keeps (DESIGN 8.1, D-30).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    /// Resolves the folder from the real environment.
    pub fn resolve() -> io::Result<DataDir> {
        Self::resolve_with(|key| std::env::var(key).ok())
    }

    /// `FILES_HOME` when it is set and not blank, otherwise `%USERPROFILE%\.files`.
    /// The lookup is a parameter because Rust 2024 makes `std::env::set_var` unsafe,
    /// so tests can't change the real environment.
    pub fn resolve_with(env: impl Fn(&str) -> Option<String>) -> io::Result<DataDir> {
        let non_blank = |key: &str| {
            env(key)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        if let Some(home) = non_blank("FILES_HOME") {
            return Ok(Self::at(home));
        }
        match non_blank("USERPROFILE") {
            Some(profile) => Ok(Self::at(Path::new(&profile).join(".files"))),
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "USERPROFILE is not set, so there is no home folder; set FILES_HOME to choose the data folder",
            )),
        }
    }

    pub fn at(root: impl Into<PathBuf>) -> DataDir {
        DataDir { root: root.into() }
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

    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }

    pub fn cache(&self) -> PathBuf {
        self.root.join("cache")
    }
}
