//! The remote edit round trip (DESIGN 9.4) against a pretend server: its files in memory,
//! with times that move when they change, and uploads that can be made to fail.

mod support;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use files_core::{ErrorCode, IpcError};
use files_net::{
    Answer, ClashChoice, EditState, EditStore, NetCache, Question, RemoteFiles, RemoteStat,
    start_edit, upload_edit,
};
use support::Script;

const SERVER: &str = "me@box.lan:22";

#[derive(Default)]
struct FakeServer {
    /// Path to bytes and mtime.
    files: Mutex<HashMap<String, (Vec<u8>, i64)>>,
    clock: AtomicU32,
    /// Uploads that fail before one goes through.
    failing_uploads: AtomicU32,
    /// Downloads that write a few bytes, then fail, before one goes through.
    failing_downloads: AtomicU32,
    /// A stat of a path holding this fails as a dropped connection would.
    stat_fails_for: Mutex<Option<String>>,
    /// Written over the local copy while an upload is under way: a save mid-upload.
    saved_during_upload: Mutex<Option<Vec<u8>>>,
    downloads: AtomicU32,
}

impl FakeServer {
    fn with(path: &str, bytes: &[u8]) -> FakeServer {
        let server = FakeServer::default();
        server.write(path, bytes);
        server
    }

    /// Someone changes a file on the server: new bytes, a later time.
    fn write(&self, path: &str, bytes: &[u8]) {
        let tick = i64::from(self.clock.fetch_add(1, Ordering::SeqCst)) + 1_700_000_000;
        self.files
            .lock()
            .unwrap()
            .insert(path.to_owned(), (bytes.to_vec(), tick));
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.files.lock().unwrap().get(path).map(|(b, _)| b.clone())
    }
}

fn not_found(path: &str) -> IpcError {
    IpcError::new(ErrorCode::NotFound, format!("{path} isn't on box.lan."))
}

impl RemoteFiles for FakeServer {
    fn host(&self) -> &str {
        "box.lan"
    }

    async fn stat(&self, path: &str) -> Result<RemoteStat, IpcError> {
        if let Some(part) = self.stat_fails_for.lock().unwrap().as_deref()
            && path.contains(part)
        {
            return Err(lost());
        }
        let files = self.files.lock().unwrap();
        let (bytes, mtime) = files.get(path).ok_or_else(|| not_found(path))?;
        Ok(RemoteStat {
            size: bytes.len() as u64,
            is_dir: false,
            mtime: *mtime,
            is_link: false,
        })
    }

    async fn download_to(&self, path: &str, local: &Path) -> Result<u64, IpcError> {
        self.downloads.fetch_add(1, Ordering::SeqCst);
        let bytes = self.read(path).ok_or_else(|| not_found(path))?;
        if self
            .failing_downloads
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            // Cut short: the first bytes only.
            std::fs::write(local, &bytes[..bytes.len().min(1)]).map_err(IpcError::from)?;
            return Err(lost());
        }
        std::fs::write(local, &bytes).map_err(IpcError::from)?;
        Ok(bytes.len() as u64)
    }

    async fn upload_from(&self, local: &Path, path: &str) -> Result<(), IpcError> {
        if self
            .failing_uploads
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            return Err(IpcError::new(
                ErrorCode::RemoteDown,
                "The connection to box.lan was lost.",
            ));
        }
        let bytes = std::fs::read(local).map_err(IpcError::from)?;
        if let Some(later) = self.saved_during_upload.lock().unwrap().take() {
            std::thread::sleep(std::time::Duration::from_millis(20));
            std::fs::write(local, later).map_err(IpcError::from)?;
        }
        self.write(path, &bytes);
        Ok(())
    }
}

fn lost() -> IpcError {
    IpcError::new(ErrorCode::RemoteDown, "The connection to box.lan was lost.").retryable()
}

fn store() -> EditStore {
    EditStore::open_in_memory().unwrap()
}

#[tokio::test]
async fn a_failed_refetch_leaves_the_copy_and_the_server_as_they_were() {
    let server = FakeServer::with("/srv/app.conf", b"version one");
    let (dir, edits) = (tempfile::tempdir().unwrap(), store());
    let first = start_edit(&server, &edits, dir.path(), SERVER, "/srv/app.conf")
        .await
        .unwrap();
    server.write("/srv/app.conf", b"version two");
    // Opened again; the download is cut short.
    server.failing_downloads.store(1, Ordering::SeqCst);
    assert!(
        start_edit(&server, &edits, dir.path(), SERVER, "/srv/app.conf")
            .await
            .is_err()
    );
    // The copy is whole and unchanged, its record too, and no partial file is left.
    assert_eq!(std::fs::read(&first.local).unwrap(), b"version one");
    assert_eq!(edits.get(SERVER, "/srv/app.conf").unwrap(), first);
    assert!(!files_net::has_unsent_change(&first));
    let folder = first.local.parent().unwrap();
    assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1);
    assert_eq!(server.read("/srv/app.conf").unwrap(), b"version two");
}

#[tokio::test]
async fn a_change_saved_while_disconnected_is_kept_when_edited_again() {
    let server = FakeServer::with("/a.txt", b"theirs");
    let (dir, edits) = (tempfile::tempdir().unwrap(), store());
    let edit = start_edit(&server, &edits, dir.path(), SERVER, "/a.txt")
        .await
        .unwrap();
    // Saved while the server wasn't connected: nothing went up.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&edit.local, b"my change").unwrap();
    assert!(files_net::has_unsent_change(&edit));
    let downloads = server.downloads.load(Ordering::SeqCst);
    // Edit again: the copy is handed back as it is, marked edited, never fetched over.
    let again = start_edit(&server, &edits, dir.path(), SERVER, "/a.txt")
        .await
        .unwrap();
    assert_eq!(again.state, EditState::Edited);
    assert_eq!(std::fs::read(&edit.local).unwrap(), b"my change");
    assert_eq!(server.downloads.load(Ordering::SeqCst), downloads);
    // Marked as unsent from the app's side too (the watch when not connected).
    edits.mark_unsent(SERVER, "/a.txt").unwrap();
    assert_eq!(
        edits.get(SERVER, "/a.txt").unwrap().state,
        EditState::Edited
    );
}

#[tokio::test]
async fn a_save_during_an_upload_is_sent_next() {
    let server = FakeServer::with("/a.txt", b"one");
    let (dir, edits) = (tempfile::tempdir().unwrap(), store());
    let edit = start_edit(&server, &edits, dir.path(), SERVER, "/a.txt")
        .await
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&edit.local, b"two").unwrap();
    *server.saved_during_upload.lock().unwrap() = Some(b"three, saved meanwhile".to_vec());
    let ask = Script::new(Vec::new());
    let sent = upload_edit(&server, &edits, SERVER, "/a.txt", ask.as_ref())
        .await
        .unwrap();
    assert_eq!(server.read("/a.txt").unwrap(), b"two");
    // The copy changed after what was sent: it still holds a change to send.
    assert!(files_net::has_unsent_change(&sent));
    upload_edit(&server, &edits, SERVER, "/a.txt", ask.as_ref())
        .await
        .unwrap();
    assert_eq!(server.read("/a.txt").unwrap(), b"three, saved meanwhile");
}

#[tokio::test]
async fn a_failed_keep_both_or_download_theirs_leaves_the_row_edited() {
    let server = FakeServer::with("/srv/a.conf", b"base");
    let (dir, edits) = (tempfile::tempdir().unwrap(), store());
    let edit = start_edit(&server, &edits, dir.path(), SERVER, "/srv/a.conf")
        .await
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&edit.local, b"mine").unwrap();
    server.write("/srv/a.conf", b"theirs");
    // Keep both can't find a free name: the connection drops.
    *server.stat_fails_for.lock().unwrap() = Some("(2)".to_owned());
    let ask = Script::new(vec![Answer::Choice(ClashChoice::KeepBoth)]);
    assert!(
        upload_edit(&server, &edits, SERVER, "/srv/a.conf", ask.as_ref())
            .await
            .is_err()
    );
    assert_eq!(
        edits.get(SERVER, "/srv/a.conf").unwrap().state,
        EditState::Edited
    );
    // Download theirs is cut short.
    *server.stat_fails_for.lock().unwrap() = None;
    server.failing_downloads.store(1, Ordering::SeqCst);
    let ask = Script::new(vec![Answer::Choice(ClashChoice::DownloadTheirsAndCompare)]);
    assert!(
        upload_edit(&server, &edits, SERVER, "/srv/a.conf", ask.as_ref())
            .await
            .is_err()
    );
    assert_eq!(
        edits.get(SERVER, "/srv/a.conf").unwrap().state,
        EditState::Edited
    );
    assert_eq!(std::fs::read(&edit.local).unwrap(), b"mine");
}

#[tokio::test]
async fn keep_both_moves_the_copy_and_a_case_twin_cant_share_it() {
    let server = FakeServer::with("/srv/a.conf", b"base");
    let (dir, edits) = (tempfile::tempdir().unwrap(), store());
    let edit = start_edit(&server, &edits, dir.path(), SERVER, "/srv/a.conf")
        .await
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&edit.local, b"mine").unwrap();
    server.write("/srv/a.conf", b"theirs");
    let ask = Script::new(vec![Answer::Choice(ClashChoice::KeepBoth)]);
    let both = upload_edit(&server, &edits, SERVER, "/srv/a.conf", ask.as_ref())
        .await
        .unwrap();
    // The copy moved with the edit to the new name's own copy path.
    assert_eq!(both.local, edit.local.with_file_name("a (2).conf"));
    assert_eq!(std::fs::read(&both.local).unwrap(), b"mine");
    // Opening theirs now fetches into its own copy, leaving mine alone.
    let theirs = start_edit(&server, &edits, dir.path(), SERVER, "/srv/a.conf")
        .await
        .unwrap();
    assert_ne!(theirs.local, both.local);
    assert_eq!(std::fs::read(&both.local).unwrap(), b"mine");
    // Two remote names differing only in case can't share one copy on this PC.
    server.write("/srv/Makefile", b"upper");
    server.write("/srv/makefile", b"lower");
    start_edit(&server, &edits, dir.path(), SERVER, "/srv/Makefile")
        .await
        .unwrap();
    let twin = start_edit(&server, &edits, dir.path(), SERVER, "/srv/makefile")
        .await
        .unwrap_err();
    assert_eq!(twin.code, ErrorCode::InUse);
}

/// File types as a PC's registry might associate them, without touching this PC's.
struct FakeAssociations(HashMap<&'static str, &'static str>);

impl files_net::Associations for FakeAssociations {
    fn dangerous(&self, ext: &str) -> bool {
        ext.eq_ignore_ascii_case("hta")
    }

    fn open_command(&self, ext: &str) -> Option<String> {
        self.0
            .get(ext.to_ascii_lowercase().as_str())
            .map(|c| (*c).to_owned())
    }
}

#[test]
fn what_open_would_run_decides_whether_a_remote_file_is_a_program() {
    let assoc = FakeAssociations(HashMap::from([
        (
            "sh",
            r#""C:\Program Files\Git\git-bash.exe" --no-cd "%L" %*"#,
        ),
        ("py", r#""C:\Windows\py.exe" "%L" %*"#),
        (
            "jar",
            r#""C:\Program Files\Java\bin\javaw.exe" -jar "%1" %*"#,
        ),
        ("pl", r#"C:\Strawberry\perl\bin\perl.exe "%1" %*"#),
        ("selfrun", r#""%1" %*"#),
        ("txt", r#"%SystemRoot%\system32\NOTEPAD.EXE %1"#),
        ("pdf", r#""C:\Program Files\Reader\reader.exe" "%1""#),
    ]));
    // Interpreters, self-running types, Windows' own unsafe list and Files' own.
    for name in [
        "deploy.sh",
        "cleanup.py",
        "tool.jar",
        "x.pl",
        "a.selfrun",
        "page.hta",
        "setup.exe",
    ] {
        assert!(files_net::is_program_with(name, &assoc), "{name}");
    }
    for name in ["notes.txt", "paper.pdf", "README", "data.unknownext"] {
        assert!(!files_net::is_program_with(name, &assoc), "{name}");
    }
    // Opening needs a program: none is set for these, so Files says so before fetching.
    assert!(files_net::has_program_to_open("notes.txt", &assoc));
    assert!(!files_net::has_program_to_open("README", &assoc));
    assert!(!files_net::has_program_to_open("data.unknownext", &assoc));
}

#[tokio::test]
async fn a_fetched_copy_carries_a_mark_of_the_web_naming_the_server_without_its_user() {
    let server = FakeServer::with("/srv/a.txt", b"text");
    let (dir, edits) = (tempfile::tempdir().unwrap(), store());
    let edit = start_edit(&server, &edits, dir.path(), SERVER, "/srv/a.txt")
        .await
        .unwrap();
    let mut stream = edit.local.as_os_str().to_os_string();
    stream.push(":Zone.Identifier");
    let mark = std::fs::read_to_string(std::path::PathBuf::from(stream)).unwrap();
    assert!(mark.contains("ZoneId=3"), "{mark}");
    assert!(
        mark.contains("HostUrl=ssh://box.lan:22/srv/a.txt"),
        "{mark}"
    );
    assert!(!mark.contains("me@"), "{mark}");
}

#[test]
fn rows_left_uploading_or_changed_turn_edited_at_start() {
    let dir = tempfile::tempdir().unwrap();
    let edits = store();
    let copy = dir.path().join("a.txt");
    std::fs::write(&copy, b"sent").unwrap();
    let (size, mtime) = files_net::copy_stamp(&copy).unwrap();
    let row = |path: &str, state| files_net::RemoteEdit {
        server: SERVER.to_owned(),
        path: path.to_owned(),
        local: copy.clone(),
        base_size: 4,
        base_mtime: 1,
        local_size: size,
        local_mtime: mtime,
        state,
    };
    edits
        .put(&row("/cut-short.txt", EditState::Uploading))
        .unwrap();
    edits.put(&row("/clean.txt", EditState::Clean)).unwrap();
    let changed = files_net::RemoteEdit {
        local_size: size + 1,
        ..row("/changed.txt", EditState::Clean)
    };
    edits.put(&changed).unwrap();
    assert_eq!(edits.recover(), 2);
    assert_eq!(
        edits.get(SERVER, "/cut-short.txt").unwrap().state,
        EditState::Edited
    );
    assert_eq!(
        edits.get(SERVER, "/changed.txt").unwrap().state,
        EditState::Edited
    );
    assert_eq!(
        edits.get(SERVER, "/clean.txt").unwrap().state,
        EditState::Clean
    );
}

#[tokio::test]
async fn saving_uploads_when_server_unchanged() {
    let server = FakeServer::with("/etc/a.conf", b"old");
    let (dir, edits) = (tempfile::tempdir().unwrap(), store());
    let edit = start_edit(&server, &edits, dir.path(), SERVER, "/etc/a.conf")
        .await
        .unwrap();
    // The copy is under remote-edits' folder for the server, with the server's bytes.
    assert!(edit.local.starts_with(dir.path()));
    assert_eq!(std::fs::read(&edit.local).unwrap(), b"old");
    assert_eq!(edit.state, EditState::Clean);
    assert_eq!(edit.base_size, 3);

    std::fs::write(&edit.local, b"new and longer").unwrap();
    let ask = Script::new(Vec::new());
    let done = upload_edit(&server, &edits, SERVER, "/etc/a.conf", ask.as_ref())
        .await
        .unwrap();
    assert_eq!(server.read("/etc/a.conf").unwrap(), b"new and longer");
    assert!(ask.asked().is_empty());
    // The new base is the server's copy now; the record says it's up to date.
    assert_eq!((done.state, done.base_size), (EditState::Clean, 14));
    assert_eq!(edits.get(SERVER, "/etc/a.conf").unwrap(), done);
}

#[tokio::test]
async fn server_change_during_edit_asks() {
    let server = FakeServer::with("/srv/a.conf", b"base");
    let (dir, edits) = (tempfile::tempdir().unwrap(), store());
    let edit = start_edit(&server, &edits, dir.path(), SERVER, "/srv/a.conf")
        .await
        .unwrap();
    std::fs::write(&edit.local, b"mine").unwrap();
    server.write("/srv/a.conf", b"theirs");

    // Download theirs and compare: theirs lands beside the copy, nothing goes up.
    let ask = Script::new(vec![Answer::Choice(ClashChoice::DownloadTheirsAndCompare)]);
    let kept = upload_edit(&server, &edits, SERVER, "/srv/a.conf", ask.as_ref())
        .await
        .unwrap();
    assert!(matches!(
        ask.asked().as_slice(),
        [Question::UploadClash { name }] if name == "a.conf"
    ));
    assert_eq!(kept.state, EditState::Edited);
    assert_eq!(server.read("/srv/a.conf").unwrap(), b"theirs");
    let theirs = edit.local.with_file_name("a (theirs).conf");
    assert_eq!(std::fs::read(theirs).unwrap(), b"theirs");

    // Keep both: mine goes up beside theirs, and later saves go there.
    let ask = Script::new(vec![Answer::Choice(ClashChoice::KeepBoth)]);
    let both = upload_edit(&server, &edits, SERVER, "/srv/a.conf", ask.as_ref())
        .await
        .unwrap();
    assert_eq!(server.read("/srv/a.conf").unwrap(), b"theirs");
    assert_eq!(server.read("/srv/a (2).conf").unwrap(), b"mine");
    assert_eq!(
        (both.path.as_str(), both.state),
        ("/srv/a (2).conf", EditState::Clean)
    );
    assert!(edits.get(SERVER, "/srv/a.conf").is_none());

    // Overwrite theirs: mine replaces it. The copy moved with the edit (F3).
    server.write("/srv/a (2).conf", b"changed again");
    std::fs::write(&both.local, b"mine, later").unwrap();
    let ask = Script::new(vec![Answer::Choice(ClashChoice::OverwriteTheirs)]);
    upload_edit(&server, &edits, SERVER, "/srv/a (2).conf", ask.as_ref())
        .await
        .unwrap();
    assert_eq!(server.read("/srv/a (2).conf").unwrap(), b"mine, later");
}

#[tokio::test]
async fn remote_programs_are_refused() {
    let server = FakeServer::default();
    let (dir, edits) = (tempfile::tempdir().unwrap(), store());
    // .hta isn't in Files' own list: Windows says opening it runs a program.
    for name in ["setup.exe", "run.bat", "tool.ps1", "app.lnk", "page.hta"] {
        let path = format!("/dl/{name}");
        server.write(&path, b"MZ");
        let refused = start_edit(&server, &edits, dir.path(), SERVER, &path)
            .await
            .unwrap_err();
        assert_eq!(refused.code, ErrorCode::Unsupported, "{name}");
        assert!(
            refused.message.contains("copy it here first"),
            "{name}: {}",
            refused.message
        );
    }
    // Nothing was fetched, and nothing recorded.
    assert_eq!(server.downloads.load(Ordering::SeqCst), 0);
    assert!(edits.all().is_empty());
}

#[tokio::test]
async fn failed_upload_retries_and_shows_try_count() {
    let server = FakeServer::with("/a.txt", b"one");
    let (dir, edits) = (tempfile::tempdir().unwrap(), store());
    let edit = start_edit(&server, &edits, dir.path(), SERVER, "/a.txt")
        .await
        .unwrap();
    std::fs::write(&edit.local, b"two").unwrap();
    server.failing_uploads.store(2, Ordering::SeqCst);
    let ask = Script::new(Vec::new());
    for tries in 1..=2u32 {
        let failed = upload_edit(&server, &edits, SERVER, "/a.txt", ask.as_ref())
            .await
            .unwrap_err();
        assert!(
            failed.message.contains(&format!("(try {tries})")),
            "{}",
            failed.message
        );
        assert!(failed.retryable);
        assert_eq!(
            edits.get(SERVER, "/a.txt").unwrap().state,
            EditState::Failed { tries }
        );
    }
    // Upload again: it goes through, and the copy is up to date.
    let done = upload_edit(&server, &edits, SERVER, "/a.txt", ask.as_ref())
        .await
        .unwrap();
    assert_eq!(done.state, EditState::Clean);
    assert_eq!(server.read("/a.txt").unwrap(), b"two");
}

#[tokio::test]
async fn clearing_the_cache_keeps_unsaved_edits() {
    let server = FakeServer::with("/a.txt", b"one");
    let data = tempfile::tempdir().unwrap();
    let cache = NetCache::open(&data.path().join("cache")).unwrap();
    let edits = store();
    let edit = start_edit(
        &server,
        &edits,
        &data.path().join("remote-edits"),
        SERVER,
        "/a.txt",
    )
    .await
    .unwrap();
    std::fs::write(&edit.local, b"unsaved change").unwrap();
    server.failing_uploads.store(1, Ordering::SeqCst);
    let ask = Script::new(Vec::new());
    let _ = upload_edit(&server, &edits, SERVER, "/a.txt", ask.as_ref()).await;
    assert!(matches!(
        edits.get(SERVER, "/a.txt").unwrap().state,
        EditState::Failed { .. }
    ));

    // Clear cache, everything: the copy and its record stay.
    cache.clear("", "", true).unwrap();
    assert_eq!(std::fs::read(&edit.local).unwrap(), b"unsaved change");
    assert!(edits.get(SERVER, "/a.txt").is_some());
}
