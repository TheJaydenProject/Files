//! Archives (DESIGN Part II "Archives"): what the archive.password dialog hands back,
//! extracting (here, to a folder of its name, to…, to the other pane) and compressing to
//! zip or 7z.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use files_archive::{ArchiveError, NewArchive};
use files_core::{ErrorCode, IpcError, name_problem};
use files_jobs::{
    CompressJob, ExtractInto, ExtractJob, ExtractSource, JobId, JobProgress, compress_refusal,
};
use serde::{Deserialize, Serialize};
use tauri::Manager;
use tauri::ipc::Channel;

use crate::AppState;
use crate::commands::listing::{ArchiveChosen, TabKey};
use crate::commands::ops::{Items, full_path, job_sink, resolve};

#[derive(Debug, Deserialize, specta::Type)]
pub struct ArchivePasswordRequest {
    /// The archive's path, as its `zip://` address names it.
    pub file: String,
    pub password: String,
}

/// The password typed in archive.password: what Files reads from that archive next uses
/// it. Kept only while Files runs.
#[tauri::command]
pub fn archive_password_set(
    state: tauri::State<'_, crate::AppState>,
    request: ArchivePasswordRequest,
) {
    state
        .panes
        .set_archive_password(&request.file, request.password);
}

/// Where an extraction puts what it takes out.
#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExtractWhere {
    /// The archive's own folder (Extract here).
    Here,
    /// A folder named for the archive, in the archive's folder (Alt+F9).
    OwnFolder,
    /// A folder typed in Extract to…, or the other pane's: made when it isn't there.
    Folder { path: String },
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct ArchiveExtractRequest {
    /// The archives chosen in a folder, or the entries chosen inside an archive.
    pub items: Items,
    pub to: ExtractWhere,
}

/// An archive archive.password asks about: its path as the dialog names it, and whether
/// the password given last was refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PasswordAsk {
    pub file: String,
    pub was_wrong: bool,
}

/// How an extraction started: as a job, or not before passwords are given.
#[derive(Debug, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExtractStart {
    Started {
        job: JobId,
    },
    /// archive.password for every one of `asks` together, so "Use for the others" can
    /// answer them all, then Extract again.
    NeedsPassword {
        asks: Vec<PasswordAsk>,
    },
}

/// How an archive's password is checked: `files_archive::check_password`, or a test's.
type PasswordCheck = dyn Fn(&Path, Option<&str>) -> Result<(), ArchiveError>;

/// Every archive of `sources` whose password is missing or wrong, named as the dialog
/// shows it; a damaged archive fails instead.
fn password_asks(
    sources: &[ExtractSource],
    check: &PasswordCheck,
) -> Result<Vec<PasswordAsk>, IpcError> {
    let mut asks: Vec<PasswordAsk> = Vec::new();
    for source in sources {
        let was_wrong = match check(&source.archive, source.password.as_deref()) {
            Ok(()) => continue,
            Err(ArchiveError::NeedsPassword) => false,
            Err(ArchiveError::WrongPassword) => true,
            Err(e) => return Err(files_vfs::archive_error(&source.archive, e)),
        };
        // Named as the dialog shows it, and as its password is kept: the plain path.
        let file = files_win::plain(&source.archive).display().to_string();
        if !asks.iter().any(|ask| ask.file.eq_ignore_ascii_case(&file)) {
            asks.push(PasswordAsk { file, was_wrong });
        }
    }
    Ok(asks)
}

/// What an extraction acts on.
enum Picked {
    /// Archives chosen in a folder: each one whole.
    Archives(Vec<PathBuf>),
    /// Entries chosen inside an archive.
    Inside(ArchiveChosen),
}

/// The archives, or the archive and its entries, an extraction takes out, and where each
/// goes; `password_of` gives the password kept for an archive.
fn sources_of(
    picked: Picked,
    to: &ExtractWhere,
    password_of: &dyn Fn(&str) -> Option<String>,
) -> Result<Vec<ExtractSource>, IpcError> {
    // A typed folder: a full path, and not a file; it is made when it isn't there. In
    // `\\?\` form, as every path here is, so a folder named `x.` is that one (B-19).
    let folder = match to {
        ExtractWhere::Folder { path } => {
            let typed = full_path(path)?;
            let folder = files_win::verbatim(&typed);
            if folder.exists() && !folder.is_dir() {
                return Err(IpcError::new(
                    ErrorCode::Invalid,
                    format!("“{}” is a file, not a folder.", typed.display()),
                ));
            }
            if let Some(why) = new_name_problem(&folder) {
                return Err(IpcError::new(ErrorCode::Invalid, why));
            }
            Some(folder)
        }
        ExtractWhere::Here | ExtractWhere::OwnFolder => None,
    };
    let into = |archive: &Path| {
        let beside = archive.parent().unwrap_or(archive).to_path_buf();
        match (to, &folder) {
            (ExtractWhere::OwnFolder, _) => ExtractInto::OwnFolder(beside),
            (_, Some(folder)) => ExtractInto::Folder(folder.clone()),
            _ => ExtractInto::Folder(beside),
        }
    };
    match picked {
        Picked::Inside(chosen) => {
            let archive = files_win::verbatim(Path::new(&chosen.file));
            Ok(vec![ExtractSource {
                into: into(&archive),
                password: password_of(&chosen.file),
                only: chosen.inner,
                base: chosen.base,
                archive,
            }])
        }
        Picked::Archives(archives) => archives
            .into_iter()
            .map(|plain| {
                let archive = files_win::verbatim(&plain);
                let name = archive
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if !files_archive::is_archive_name(&name) || !archive.is_file() {
                    return Err(IpcError::new(
                        ErrorCode::Unsupported,
                        format!("“{name}” isn't an archive Files extracts."),
                    ));
                }
                Ok(ExtractSource {
                    into: into(&archive),
                    // Passwords are kept under the plain path the dialog names.
                    password: password_of(&files_win::plain(&archive).display().to_string()),
                    only: Vec::new(),
                    base: String::new(),
                    archive,
                })
            })
            .collect(),
    }
}

/// Why a folder an extraction would make can't be: the first name in `folder`, below its
/// deepest folder that is there, that Windows can't take, in words. Names already there
/// are folders Files reaches through `\\?\` paths (B-19), so they stand.
fn new_name_problem(folder: &Path) -> Option<String> {
    let mut missing = Vec::new();
    let mut at = folder;
    while !at.exists() {
        match (at.file_name(), at.parent()) {
            (Some(name), Some(parent)) => {
                missing.push(name.to_string_lossy().into_owned());
                at = parent;
            }
            _ => break,
        }
    }
    missing
        .iter()
        .rev()
        .find_map(|name| name_problem(name).map(|problem| problem.explain(name)))
}

/// The archive's file name: `name` as typed, with the format's ending once.
fn archive_name(name: &str, format: NewArchive) -> Result<String, IpcError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "Give the archive a name.",
        ));
    }
    let ending = format.extension();
    let has_ending = name.len() > ending.len()
        && name.is_char_boundary(name.len() - ending.len())
        && name[name.len() - ending.len()..].eq_ignore_ascii_case(ending);
    let full = if has_ending {
        name.to_owned()
    } else {
        format!("{name}{ending}")
    };
    match name_problem(&full) {
        Some(problem) => Err(IpcError::new(ErrorCode::Invalid, problem.explain(&full))),
        None => Ok(full),
    }
}

/// Extract here, to a folder of its name, to… or to the other pane, as a job on
/// `channel`. Every archive's password is checked first, so nothing is written before
/// archive.password has what it needs. Off the window's thread: it reads the archives.
#[tauri::command(async)]
pub fn archive_extract(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ArchiveExtractRequest,
    channel: Channel<JobProgress>,
) -> Result<ExtractStart, IpcError> {
    let inside = match &request.items {
        Items::Chosen {
            tab,
            generation,
            cursor,
        } => {
            let key = TabKey {
                window: window.label().to_owned(),
                tab: *tab,
            };
            state.panes.archive_chosen(&key, *generation, *cursor)?
        }
        Items::Paths { .. } => None,
    };
    let picked = match inside {
        Some(chosen) => Picked::Inside(chosen),
        None => Picked::Archives(resolve(request.items, &window, &state)?),
    };
    let password_of = |file: &str| state.panes.archive_password(file);
    let sources = sources_of(picked, &request.to, &password_of)?;
    let asks = password_asks(&sources, &files_archive::check_password)?;
    if !asks.is_empty() {
        return Ok(ExtractStart::NeedsPassword { asks });
    }
    let job = ExtractJob::new(sources).journal(Arc::clone(&state.journal));
    let sink = job_sink(window.app_handle(), "Extract", channel, |_| {});
    Ok(ExtractStart::Started {
        job: state.jobs.start(Box::new(job), sink),
    })
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct ArchiveCountRequest {
    pub items: Items,
}

/// How many items Extract to… and Compress to zip or 7z… act on ("Extract 3 items to"):
/// entries chosen inside an archive too, where the operations' own count refuses.
#[tauri::command(async)]
pub fn archive_count(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ArchiveCountRequest,
) -> Result<u32, IpcError> {
    match request.items {
        Items::Paths { paths } => Ok(u32::try_from(paths.len()).unwrap_or(u32::MAX)),
        Items::Chosen {
            tab,
            generation,
            cursor,
        } => {
            let key = TabKey {
                window: window.label().to_owned(),
                tab,
            };
            match state.panes.archive_chosen(&key, generation, cursor)? {
                Some(chosen) => Ok(u32::try_from(chosen.inner.len()).unwrap_or(u32::MAX)),
                None => Ok(state.panes.describe(&key, generation, cursor)?.0),
            }
        }
    }
}

/// The two kinds of archive the Compress dialog offers.
#[derive(Debug, Clone, Copy, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ArchiveFormat {
    Zip,
    SevenZ,
}

impl From<ArchiveFormat> for NewArchive {
    fn from(format: ArchiveFormat) -> Self {
        match format {
            ArchiveFormat::Zip => NewArchive::Zip,
            ArchiveFormat::SevenZ => NewArchive::SevenZ,
        }
    }
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct ArchiveCompressRequest {
    pub items: Items,
    /// The folder it is made in: on the local disk.
    pub folder: String,
    /// Its name, with or without the format's ending.
    pub name: String,
    pub format: ArchiveFormat,
}

/// Compress to zip or 7z…, and the one-click Compress to "<name>.zip" and ".7z": one
/// archive of the chosen items, as a job on `channel`. A folder that isn't on the local
/// disk is refused here, before a job starts.
#[tauri::command(async)]
pub fn archive_compress(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ArchiveCompressRequest,
    channel: Channel<JobProgress>,
) -> Result<JobId, IpcError> {
    let folder = full_path(&request.folder)?;
    if let Some(refusal) = compress_refusal(&folder, files_win::drive_kind(&folder)) {
        return Err(refusal);
    }
    // In `\\?\` form, so a folder named `x.` is that one, not `x` (B-19).
    if !files_win::verbatim(&folder).is_dir() {
        return Err(IpcError::new(
            ErrorCode::NotFound,
            format!("There's no folder at “{}”.", folder.display()),
        ));
    }
    let format = NewArchive::from(request.format);
    let name = archive_name(&request.name, format)?;
    let sources = resolve(request.items, &window, &state)?;
    let job = CompressJob::new(sources, folder, name, format).journal(Arc::clone(&state.journal));
    let sink = job_sink(window.app_handle(), "Compress", channel, |_| {});
    Ok(state.jobs.start(Box::new(job), sink))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_password(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn archives_chosen_in_a_folder_go_here_beside_them_or_to_a_folder() {
        let d = tempfile::tempdir().unwrap();
        let zip = d.path().join("pack.zip");
        let tgz = d.path().join("site.tar.gz");
        for path in [&zip, &tgz] {
            std::fs::write(path, b"x").unwrap();
        }
        let picked = || Picked::Archives(vec![zip.clone(), tgz.clone()]);
        let password_of = |file: &str| file.ends_with(".zip").then(|| "pw".to_owned());
        // Every path in `\\?\` form (B-19).
        let v = |path: &Path| files_win::verbatim(path);

        let here = sources_of(picked(), &ExtractWhere::Here, &password_of).unwrap();
        assert_eq!(
            here.iter()
                .map(|s| (s.archive.clone(), s.into.clone()))
                .collect::<Vec<_>>(),
            [
                (v(&zip), ExtractInto::Folder(v(d.path()))),
                (v(&tgz), ExtractInto::Folder(v(d.path()))),
            ]
        );
        assert_eq!(here[0].password.as_deref(), Some("pw"));
        assert_eq!(here[1].password, None);
        assert!(here.iter().all(|s| s.only.is_empty() && s.base.is_empty()));

        let own = sources_of(picked(), &ExtractWhere::OwnFolder, &no_password).unwrap();
        assert_eq!(own[1].into, ExtractInto::OwnFolder(v(d.path())));

        let elsewhere = d.path().join("new folder");
        let to = ExtractWhere::Folder {
            path: elsewhere.display().to_string(),
        };
        let typed = sources_of(picked(), &to, &no_password).unwrap();
        assert_eq!(typed[0].into, ExtractInto::Folder(v(&elsewhere)));
    }

    #[test]
    fn an_archive_in_a_folder_ending_in_a_dot_is_the_one_read() {
        // A plain path to x.\pack.zip reads x\pack.zip; extraction works in `\\?\` form
        // (B-19), and keeps the password under the plain path the dialog names.
        let d = tempfile::tempdir().unwrap();
        let dot = PathBuf::from(format!(r"\\?\{}\x.", d.path().display()));
        std::fs::create_dir(&dot).unwrap();
        std::fs::write(dot.join("pack.zip"), b"x").unwrap();
        let plain = d.path().join("x.").join("pack.zip");
        let plain_text = plain.display().to_string();
        let password_of = |file: &str| (file == plain_text).then(|| "pw".to_owned());
        let sources = sources_of(
            Picked::Archives(vec![plain.clone()]),
            &ExtractWhere::Here,
            &password_of,
        )
        .unwrap();
        assert_eq!(sources[0].archive, dot.join("pack.zip"));
        assert_eq!(sources[0].password.as_deref(), Some("pw"));
        assert_eq!(sources[0].into, ExtractInto::Folder(dot.clone()));
        // A typed folder ending in a dot is that folder, too.
        let to = ExtractWhere::Folder {
            path: d.path().join("x.").display().to_string(),
        };
        let typed = sources_of(Picked::Archives(vec![plain]), &to, &password_of).unwrap();
        assert_eq!(typed[0].into, ExtractInto::Folder(dot));
    }

    #[test]
    fn every_archive_that_needs_a_password_is_asked_about_at_once() {
        // "Use for the others" can answer only archives asked about together.
        let sources: Vec<ExtractSource> = [r"C:\x\a.zip", r"C:\x\b.7z", r"C:\x\c.zip"]
            .iter()
            .map(|file| ExtractSource {
                archive: PathBuf::from(format!(r"\\?\{file}")),
                password: None,
                only: Vec::new(),
                base: String::new(),
                into: ExtractInto::Folder(PathBuf::from(r"\\?\C:\x")),
            })
            .collect();
        let check = |path: &Path, _: Option<&str>| match path.file_name().and_then(|n| n.to_str()) {
            Some("a.zip") => Err(ArchiveError::NeedsPassword),
            Some("b.7z") => Err(ArchiveError::WrongPassword),
            _ => Ok(()),
        };
        assert_eq!(
            password_asks(&sources, &check).unwrap(),
            [
                PasswordAsk {
                    file: r"C:\x\a.zip".to_owned(),
                    was_wrong: false
                },
                PasswordAsk {
                    file: r"C:\x\b.7z".to_owned(),
                    was_wrong: true
                },
            ]
        );
        // A damaged archive says so instead.
        let broken = |_: &Path, _: Option<&str>| Err(ArchiveError::Corrupt("bad".to_owned()));
        assert!(password_asks(&sources, &broken).is_err());
    }

    #[test]
    fn a_typed_folder_name_windows_cant_take_is_refused_with_why() {
        // Refused here, so the dialog keeps the text and says why, instead of a job that
        // starts and fails "Something unexpected went wrong."
        let d = tempfile::tempdir().unwrap();
        let zip = d.path().join("pack.zip");
        std::fs::write(&zip, b"x").unwrap();
        for name in ["bad|name", "con", "trail."] {
            let to = ExtractWhere::Folder {
                path: d.path().join("out").join(name).display().to_string(),
            };
            let refused =
                sources_of(Picked::Archives(vec![zip.clone()]), &to, &no_password).unwrap_err();
            let why = name_problem(name).unwrap().explain(name);
            assert_eq!(
                (refused.code, refused.message),
                (ErrorCode::Invalid, why),
                "{name}"
            );
        }
        // An awkward name already there is that folder, which Files reaches (B-19).
        let dot = PathBuf::from(format!(r"\\?\{}\x.", d.path().display()));
        std::fs::create_dir(&dot).unwrap();
        let to = ExtractWhere::Folder {
            path: d.path().join("x.").display().to_string(),
        };
        assert!(sources_of(Picked::Archives(vec![zip]), &to, &no_password).is_ok());
    }

    #[test]
    fn what_isnt_an_archive_or_a_folder_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let notes = d.path().join("notes.txt");
        std::fs::write(&notes, b"x").unwrap();
        let refused = sources_of(
            Picked::Archives(vec![notes.clone()]),
            &ExtractWhere::Here,
            &no_password,
        )
        .unwrap_err();
        assert_eq!(
            (refused.code, refused.message.as_str()),
            (
                ErrorCode::Unsupported,
                "“notes.txt” isn't an archive Files extracts."
            )
        );
        // A folder to extract into can't be a file, nor a place that isn't a full path.
        let zip = d.path().join("pack.zip");
        std::fs::write(&zip, b"x").unwrap();
        for path in [notes.display().to_string(), "relative\\folder".to_owned()] {
            let to = ExtractWhere::Folder { path };
            assert!(sources_of(Picked::Archives(vec![zip.clone()]), &to, &no_password).is_err());
        }
    }

    #[test]
    fn entries_chosen_inside_an_archive_keep_their_folder_inside() {
        let chosen = ArchiveChosen {
            file: r"C:\x\pack.zip".to_owned(),
            base: "docs".to_owned(),
            inner: vec![r"docs\guide.md".to_owned(), r"docs\deep".to_owned()],
        };
        let password_of = |_: &str| Some("pw".to_owned());
        let sources =
            sources_of(Picked::Inside(chosen), &ExtractWhere::Here, &password_of).unwrap();
        assert_eq!(
            sources,
            [ExtractSource {
                archive: PathBuf::from(r"\\?\C:\x\pack.zip"),
                password: Some("pw".to_owned()),
                only: vec![r"docs\guide.md".to_owned(), r"docs\deep".to_owned()],
                base: "docs".to_owned(),
                // Here, inside an archive, is the folder the archive is in.
                into: ExtractInto::Folder(PathBuf::from(r"\\?\C:\x")),
            }]
        );
    }

    #[test]
    fn an_archive_is_named_as_typed_with_its_ending_once() {
        assert_eq!(
            archive_name("photos", NewArchive::Zip).unwrap(),
            "photos.zip"
        );
        assert_eq!(
            archive_name(" photos ", NewArchive::SevenZ).unwrap(),
            "photos.7z"
        );
        assert_eq!(
            archive_name("photos.ZIP", NewArchive::Zip).unwrap(),
            "photos.ZIP"
        );
        assert_eq!(archive_name("v1.2", NewArchive::Zip).unwrap(), "v1.2.zip");
        for bad in ["", "   ", "a:b", "con"] {
            let e = archive_name(bad, NewArchive::Zip).unwrap_err();
            assert_eq!(e.code, ErrorCode::Invalid, "{bad:?}");
        }
        assert_eq!(
            archive_name("", NewArchive::Zip).unwrap_err().message,
            "Give the archive a name."
        );
    }
}
