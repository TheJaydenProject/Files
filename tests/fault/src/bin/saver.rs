//! Saves config.toml over and over as Files does, for the fault tests to kill mid-save:
//! `saver <data folder>`; it never stops by itself.

#![forbid(unsafe_code)]

use files_settings::{DataDir, Settings};
use toml_edit::value;

fn main() {
    let Some(root) = std::env::args_os().nth(1) else {
        eprintln!("usage: saver <data folder>");
        std::process::exit(2);
    };
    let settings = Settings::load(DataDir::at(root));
    let mut is_larger = true;
    loop {
        // Two valid values in turn, so every save changes the file.
        let scale = if is_larger { 1.25 } else { 1.0 };
        is_larger = !is_larger;
        if let Err(e) = settings.set_config("look.scale", value(scale)) {
            eprintln!("{e:?}");
        }
    }
}
