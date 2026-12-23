#![forbid(unsafe_code)]
//! Reads, validates and atomically writes the TOML files in the data folder.

mod config;
mod paths;
mod state;
mod store;

pub use config::{Config, KeyBinding, LookConfig, Material, Theme};
pub use paths::DataDir;
pub use state::{Flags, State};
pub use store::{SettingsProblem, TomlStore};
