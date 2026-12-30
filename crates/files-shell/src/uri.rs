//! `files-app://` links (DESIGN §7.5, B-11): registered only when you switch them on,
//! removed only while they're Files' own, and parsed strictly, since any web page can
//! open one.

use std::path::Path;

use files_win::RegValue;

use crate::{RegRoot, TakeoverError};

/// What a `files-app://` link asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppLink {
    /// The Settings window.
    Settings,
    /// Accept remote connections (Link).
    LinkServeOn,
    /// Stop accepting them.
    LinkServeOff,
    /// Drop the peers connected now.
    LinkDisconnect,
    /// Add a peer.
    LinkAdd,
}

/// A link Files doesn't open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkError {
    /// Not one of the links in DESIGN §7.5, written exactly.
    Unknown,
}

const CLASSES: &str = r"Software\Classes";
/// Longer than any known link, so a page can't hand Files a huge string to read.
const LONGEST: usize = 64;
const LINKS: [(&str, AppLink); 5] = [
    ("settings", AppLink::Settings),
    ("link-serve-on", AppLink::LinkServeOn),
    ("link-serve-off", AppLink::LinkServeOff),
    ("link-disconnect", AppLink::LinkDisconnect),
    ("link-add", AppLink::LinkAdd),
];

/// Reads a `files-app://` link: one of the known names, with at most the one trailing
/// slash browsers add, and nothing else.
pub fn parse_files_app(uri: &str) -> Result<AppLink, LinkError> {
    if uri.len() > LONGEST {
        return Err(LinkError::Unknown);
    }
    let uri = uri.to_ascii_lowercase();
    let name = uri.strip_prefix("files-app://").ok_or(LinkError::Unknown)?;
    let name = name.strip_suffix('/').unwrap_or(name);
    LINKS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, link)| *link)
        .ok_or(LinkError::Unknown)
}

/// Whether Files asks before doing what `link` says: anything that changes state does.
pub fn requires_confirmation(link: &AppLink) -> bool {
    matches!(link, AppLink::LinkServeOn | AppLink::LinkAdd)
}

fn scheme_key(root: &RegRoot, scheme: &str) -> String {
    root.path(&format!(r"{CLASSES}\{scheme}"))
}

fn command_key(root: &RegRoot, scheme: &str) -> String {
    format!(r"{}\shell\open\command", scheme_key(root, scheme))
}

fn current_command(root: &RegRoot, scheme: &str) -> Result<Option<String>, TakeoverError> {
    Ok(files_win::hkcu_get(&command_key(root, scheme), "")?.and_then(|v| v.as_text()))
}

/// The program a shell command runs: its first word, quoted or not.
fn program(command: &str) -> &str {
    let command = command.trim_start();
    match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(""),
        None => command.split(' ').next().unwrap_or(""),
    }
}

fn opens_files(command: &str) -> bool {
    Path::new(program(command))
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("files.exe"))
}

/// Registers `scheme` to open `"<exe>" --uri "%1"`; another app's scheme is left alone.
pub fn register_scheme(root: &RegRoot, scheme: &str, exe: &Path) -> Result<(), TakeoverError> {
    if let Some(now) = current_command(root, scheme)?
        && !opens_files(&now)
    {
        return Err(TakeoverError::OwnedByOther {
            key: command_key(root, scheme),
            value: now,
        });
    }
    let key = scheme_key(root, scheme);
    files_win::hkcu_set(&key, "", &RegValue::string("URL:Files link"))?;
    files_win::hkcu_set(&key, "URL Protocol", &RegValue::string(""))?;
    let command = format!("\"{}\" --uri \"%1\"", exe.display());
    files_win::hkcu_set(&command_key(root, scheme), "", &RegValue::string(&command))?;
    Ok(())
}

/// Removes `scheme` if it's Files' own; true when it was removed.
pub fn unregister_scheme(root: &RegRoot, scheme: &str) -> Result<bool, TakeoverError> {
    if !scheme_is_ours(root, scheme) {
        return Ok(false);
    }
    files_win::hkcu_delete_tree(&scheme_key(root, scheme))?;
    Ok(true)
}

/// Whether a scheme's `command` runs `exe` itself (not just some files.exe): Windows
/// compares paths whatever their case.
fn opens_exe(command: &str, exe: &Path) -> bool {
    let named = program(command);
    !named.is_empty() && named.eq_ignore_ascii_case(&exe.display().to_string())
}

/// Whether `scheme` opens `exe` itself now: links this very Files registered.
pub fn scheme_opens(root: &RegRoot, scheme: &str, exe: &Path) -> bool {
    current_command(root, scheme)
        .ok()
        .flatten()
        .is_some_and(|command| opens_exe(&command, exe))
}

/// Whether `scheme` opens a Files exe now.
pub fn scheme_is_ours(root: &RegRoot, scheme: &str) -> bool {
    current_command(root, scheme)
        .ok()
        .flatten()
        .is_some_and(|command| opens_files(&command))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILES: &str = r"C:\Users\me\AppData\Local\Files\files.exe";
    const COMMAND: &str = r"Software\Classes\files-app\shell\open\command";

    /// A sandbox of the test's own, removed however the test ends.
    struct Sandbox(RegRoot);

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = self.0.remove_sandbox();
        }
    }

    fn sandbox(test: &str) -> Sandbox {
        Sandbox(RegRoot::sandbox(&format!(
            "uri-{test}-{}",
            std::process::id()
        )))
    }

    fn text(root: &RegRoot, key: &str, name: &str) -> Option<String> {
        files_win::hkcu_get(&root.path(key), name)
            .unwrap()
            .and_then(|v| v.as_text())
    }

    #[test]
    fn a_scheme_opens_this_files_only_when_its_command_names_this_exe() {
        let exe = Path::new(FILES);
        assert!(opens_exe(&format!("\"{FILES}\" --uri \"%1\""), exe));
        assert!(opens_exe(
            r#""c:\users\me\appdata\local\files\FILES.EXE" --uri "%1""#,
            exe
        ));
        // Another copy of Files (a build somewhere else) isn't this one.
        assert!(!opens_exe(
            r#""D:\dev\target\debug\files.exe" --uri "%1""#,
            exe
        ));
        assert!(!opens_exe("", exe));
    }

    #[test]
    fn state_changing_links_ask_first() {
        assert!(requires_confirmation(&AppLink::LinkServeOn));
        assert!(requires_confirmation(&AppLink::LinkAdd));
        for link in [
            AppLink::Settings,
            AppLink::LinkServeOff,
            AppLink::LinkDisconnect,
        ] {
            assert!(!requires_confirmation(&link), "{link:?}");
        }
    }

    #[test]
    fn known_links_parse() {
        assert_eq!(
            parse_files_app("files-app://settings"),
            Ok(AppLink::Settings)
        );
        assert_eq!(
            parse_files_app("files-app://settings/"),
            Ok(AppLink::Settings),
            "browsers add a slash"
        );
        assert_eq!(
            parse_files_app("FILES-APP://Link-Serve-On"),
            Ok(AppLink::LinkServeOn)
        );
        assert_eq!(
            parse_files_app("files-app://link-serve-off"),
            Ok(AppLink::LinkServeOff)
        );
        assert_eq!(
            parse_files_app("files-app://link-disconnect"),
            Ok(AppLink::LinkDisconnect)
        );
        assert_eq!(
            parse_files_app("files-app://link-add"),
            Ok(AppLink::LinkAdd)
        );
    }

    #[test]
    fn unknown_links_are_rejected() {
        let long = format!("files-app://settings{}", "/".repeat(4096));
        for uri in [
            "files-app://format-c",
            "files-app://settings?x=1",
            "files-app://settings#top",
            "files-app://settings/../link-add",
            "files-app://settings//",
            "files-app:settings",
            "files://settings",
            "files-app://",
            " files-app://settings",
            "",
            long.as_str(),
        ] {
            assert_eq!(parse_files_app(uri), Err(LinkError::Unknown), "{uri}");
        }
    }

    #[test]
    fn registration_refuses_foreign_owner() {
        let sandbox = sandbox("foreign");
        let root = &sandbox.0;
        let theirs = r#""C:\Other\app.exe" "%1""#;
        files_win::hkcu_set(&root.path(COMMAND), "", &RegValue::string(theirs)).unwrap();
        let refused = register_scheme(root, "files-app", Path::new(FILES));
        assert!(
            matches!(refused, Err(TakeoverError::OwnedByOther { .. })),
            "{refused:?}"
        );
        assert_eq!(
            text(root, COMMAND, "").as_deref(),
            Some(theirs),
            "nothing written"
        );
        assert!(!scheme_is_ours(root, "files-app"));
        assert!(
            !unregister_scheme(root, "files-app").unwrap(),
            "another app's key stays"
        );
        assert_eq!(text(root, COMMAND, "").as_deref(), Some(theirs));
    }

    #[test]
    fn registering_writes_the_link_and_removes_it_cleanly() {
        let sandbox = sandbox("own");
        let root = &sandbox.0;
        register_scheme(root, "files-app", Path::new(FILES)).unwrap();
        let key = r"Software\Classes\files-app";
        assert_eq!(text(root, key, "URL Protocol").as_deref(), Some(""));
        assert_eq!(
            text(root, COMMAND, "").as_deref(),
            Some(format!("\"{FILES}\" --uri \"%1\"").as_str())
        );
        assert!(scheme_is_ours(root, "files-app"));
        // Registering again (a newer Files, say) just points it at that exe.
        register_scheme(root, "files-app", Path::new(r"D:\Files\files.exe")).unwrap();
        assert!(unregister_scheme(root, "files-app").unwrap());
        assert!(!files_win::hkcu_key_exists(&root.path(key)));
        assert!(!scheme_is_ours(root, "files-app"));
    }
}
