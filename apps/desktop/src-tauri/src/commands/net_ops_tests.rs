//! The remote jobs driven through LinkSide, as F7, F8 and Del start them, against the
//! WebDAV test server on 127.0.0.1, and a server tab's chosen rows through Panes (review
//! G12, G24, G25). Kept apart from net_ops.rs's own tests so the same file also runs
//! against the first round's code.

#[path = "../../../../../crates/files-net/tests/dav_server/mod.rs"]
mod dav_server;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use files_core::{Address, ErrorCode, IpcError};
use files_jobs::{
    Answer, AnswerDto, CopyMode, JobProgress, JobState, JobWork, Question, Queue, RemoteCopyJob,
};
use files_net::Remotes;

use self::dav_server::{DavOptions, DavServer};
use super::{LinkSide, checked_name};
use crate::commands::listing::{ListingDelta, Panes, SelectChange, TabId, TabKey};

/// No password is kept: the test server asks for none.
struct NoSecrets;

impl files_net::SecretStore for NoSecrets {
    fn load(&self, _: &files_net::Connection) -> Result<Option<files_net::Secret>, IpcError> {
        Ok(None)
    }

    fn save(&self, _: &files_net::Connection, _: &files_net::Secret) -> Result<(), IpcError> {
        Ok(())
    }
}

/// Nobody answers: the test server asks nothing.
struct NoAnswers;

impl files_net::Questions for NoAnswers {
    fn ask(
        &self,
        _: files_net::Question,
    ) -> Pin<Box<dyn Future<Output = files_net::Answer> + Send + '_>> {
        Box::pin(async { files_net::Answer::Cancel })
    }
}

/// The WebDAV test server, and a job's side connected to it as the app connects.
struct Served {
    rt: tokio::runtime::Runtime,
    server: DavServer,
    side: Arc<LinkSide>,
}

impl Served {
    /// Holding `files`: a path ending in `/` is a folder, any other a file and its text.
    fn new(options: DavOptions, files: &[(&str, &str)]) -> Served {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let server = rt.block_on(DavServer::start(options));
        for (path, text) in files {
            if path.ends_with('/') {
                rt.block_on(server.mkcol(path));
            } else {
                rt.block_on(server.put(path, text.as_bytes()));
            }
        }
        let remotes = Arc::new(Remotes::new().unwrap());
        let url = format!("http://127.0.0.1:{}/", server.port);
        let live = remotes
            .connect_dav(
                &Address::parse(&url).unwrap(),
                Arc::new(NoSecrets),
                Arc::new(NoAnswers),
            )
            .unwrap();
        let side = Arc::new(LinkSide {
            remotes,
            server: live.key.clone(),
            host_url: url,
        });
        Served { rt, server, side }
    }

    fn text(&self, path: &str) -> Option<String> {
        self.rt
            .block_on(self.server.get(path))
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    fn put(&self, path: &str, text: &str) {
        self.rt.block_on(self.server.put(path, text.as_bytes()));
    }
}

/// Runs `work` on a queue as the app does, each question answered by `reply`: its last
/// progress.
fn run(work: Box<dyn JobWork>, mut reply: impl FnMut(&Question) -> Answer) -> JobProgress {
    let queue = Queue::new(|_| false);
    let (tx, rx) = mpsc::channel::<JobProgress>();
    let job = queue.start(
        work,
        Arc::new(move |progress: JobProgress| {
            let _ = tx.send(progress);
        }),
    );
    let mut answered = None;
    loop {
        let progress = rx
            .recv_timeout(Duration::from_secs(60))
            .expect("the job went quiet");
        match progress.state {
            JobState::Done | JobState::Failed | JobState::Cancelled => return progress,
            JobState::WaitingForAnswer if answered != Some(progress.seq) => {
                let question = progress.question.as_ref().expect("a question");
                let answer = reply(question);
                answered = Some(progress.seq);
                queue.answer(
                    job,
                    progress.seq,
                    AnswerDto {
                        answer,
                        for_all: false,
                    },
                );
            }
            _ => {}
        }
    }
}

fn read(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| format!("({e})"))
}

#[test]
fn a_move_from_a_server_deletes_only_what_it_fetched() {
    // Review C4 (G4) through LinkSide: a file that reaches the server's folder while the
    // move runs was never fetched, so it and its folder stay.
    let served = Served::new(
        DavOptions::default(),
        &[
            ("/docs/", ""),
            ("/docs/a.txt", "alpha"),
            ("/docs/b.txt", "beta"),
        ],
    );
    let here = tempfile::tempdir().unwrap();
    std::fs::create_dir(here.path().join("docs")).unwrap();
    std::fs::write(here.path().join("docs").join("a.txt"), "old").unwrap();
    let job = RemoteCopyJob::download(
        served.side.clone(),
        vec!["/docs".to_owned()],
        here.path().to_path_buf(),
        CopyMode::Move,
    );
    let last = run(Box::new(job), |question| match question {
        Question::Clash { target, .. } if target.is_dir => Answer::Merge,
        Question::Clash { .. } => {
            served.put("/docs/late.txt", "late");
            Answer::Replace
        }
        other => panic!("asked {other:?}"),
    });
    assert_eq!(served.text("/docs/late.txt").as_deref(), Some("late"));
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(read(&here.path().join("docs").join("a.txt")), "alpha");
    assert_eq!(read(&here.path().join("docs").join("b.txt")), "beta");
    assert_eq!(served.text("/docs/a.txt"), None);
    assert_eq!(served.text("/docs/b.txt"), None);
}

#[test]
fn a_move_from_a_server_leaves_names_skipped_at_the_names_question() {
    // Review C1 (G1) through LinkSide: "nul" can't be a name here; Skip keeps it on the
    // server, and the folder holding it too.
    let served = Served::new(
        DavOptions::default(),
        &[
            ("/docs/", ""),
            ("/docs/nul", "device"),
            ("/docs/ok.txt", "fine"),
        ],
    );
    let here = tempfile::tempdir().unwrap();
    let job = RemoteCopyJob::download(
        served.side.clone(),
        vec!["/docs".to_owned()],
        here.path().to_path_buf(),
        CopyMode::Move,
    );
    let last = run(Box::new(job), |question| match question {
        Question::Names { .. } => Answer::Skip,
        other => panic!("asked {other:?}"),
    });
    assert_eq!(served.text("/docs/nul").as_deref(), Some("device"));
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(read(&here.path().join("docs").join("ok.txt")), "fine");
    assert_eq!(served.text("/docs/ok.txt"), None);
    let summary = last.summary.expect("a summary");
    assert!(summary.items_skipped >= 1, "{summary:?}");
}

#[test]
fn an_upload_never_replaces_a_file_it_couldnt_look_at() {
    // Review C3 (G3) through LinkSide: the server's answer about /docs/a.txt can't be
    // read, which says nothing about whether it's there; Skip keeps the server's file.
    let served = Served::new(
        DavOptions {
            broken_folder: Some("/docs/a.txt".to_owned()),
            ..DavOptions::default()
        },
        &[("/docs/", ""), ("/docs/a.txt", "theirs")],
    );
    let here = tempfile::tempdir().unwrap();
    let mine = here.path().join("a.txt");
    std::fs::write(&mine, "mine").unwrap();
    let job = RemoteCopyJob::upload(
        served.side.clone(),
        vec![mine.clone()],
        "/docs".to_owned(),
        CopyMode::Copy,
    );
    let mut asked = Vec::new();
    let last = run(Box::new(job), |question| {
        asked.push(format!("{question:?}"));
        Answer::Skip
    });
    assert_eq!(served.text("/docs/a.txt").as_deref(), Some("theirs"));
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].starts_with("Failed"), "{asked:?}");
    assert_eq!(read(&mine), "mine");
}

#[test]
fn a_new_name_on_a_server_holds_no_control_characters() {
    // Review G25: NUL and other control characters reach the server as part of a name
    // no listing can show.
    for bad in ["a\0b", "bell\u{7}", "two\nlines", "tab\there"] {
        assert_eq!(
            checked_name(bad).unwrap_err().code,
            ErrorCode::Invalid,
            "{bad:?}"
        );
    }
    assert_eq!(checked_name(" ok.txt ").unwrap(), "ok.txt");
}

/// A server tab in `panes` on `address`, listed from the offline cache holding `names`.
fn server_tab(panes: &Panes, dir: &std::path::Path, address: &str, names: &[&str]) -> ListingDelta {
    let settings = Arc::new(files_settings::Settings::load(files_settings::DataDir::at(
        dir,
    )));
    let cache = Arc::new(files_net::NetCache::open(&dir.join("cache")).unwrap());
    let rows: Vec<files_win::RawEntry> = names
        .iter()
        .map(|name| files_win::RawEntry {
            name: name.encode_utf16().collect(),
            attributes: 0,
            size: 1,
            created: 0,
            modified: 0,
            accessed: 0,
            file_id: 0,
            reparse_tag: 0,
        })
        .collect();
    cache
        .store_listing("me@box.lan:22", "/srv", &rows, 1)
        .unwrap();
    let remotes = Arc::new(Remotes::new().unwrap());
    panes.use_remotes(Arc::new(crate::commands::net::RemoteSource::new(
        Some(remotes),
        Some(cache),
        settings,
    )));
    let (tx, rx) = mpsc::channel();
    panes
        .open(&tab(), address, None, None, move |delta| {
            let _ = tx.send(delta);
        })
        .unwrap();
    rx.iter().find(|d: &ListingDelta| d.done).unwrap()
}

fn tab() -> TabKey {
    TabKey {
        window: "main".to_owned(),
        tab: TabId(1),
    }
}

#[test]
fn a_server_tab_puts_the_cursor_on_a_name_only_the_servers_fresh_rows_hold() {
    // Found in the second round's in-app check: a server tab shows its cached rows, done,
    // before the server's own rows replace them, so after F2 or New folder there the
    // cursor never reached the new name.
    let served = Served::new(
        DavOptions::default(),
        &[("/docs/", ""), ("/docs/a.txt", "a")],
    );
    let d = tempfile::tempdir().unwrap();
    let settings = Arc::new(files_settings::Settings::load(files_settings::DataDir::at(
        d.path(),
    )));
    let cache = Arc::new(files_net::NetCache::open(&d.path().join("cache")).unwrap());
    let source = Arc::new(crate::commands::net::RemoteSource::new(
        Some(served.side.remotes.clone()),
        Some(cache),
        settings,
    ));
    let panes = Panes::default();
    panes.use_remotes(source.clone());
    let (tx, rx) = mpsc::channel();
    let at = format!("http://127.0.0.1:{}/docs", served.server.port);
    panes
        .open(&tab(), &at, None, None, move |delta| {
            let _ = tx.send(delta);
        })
        .unwrap();
    rx.iter().find(|d: &ListingDelta| d.done).unwrap();
    // A name only the server has, as after a rename there.
    served.put("/docs/b.txt", "b");
    source.check_now(&served.side.server, "/docs");
    panes.refresh(&tab(), Some("b.txt".to_owned())).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut chosen = None;
    while let Ok(delta) =
        rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
    {
        if delta.select_row.is_some() {
            chosen = delta.select_row;
            break;
        }
    }
    assert_eq!(chosen, Some(1));
}

#[test]
fn a_server_tab_names_its_chosen_rows_and_never_a_path_or_a_name_that_isnt_one() {
    // Review G12 and G24: what F7, F8 and Del act on in a server's tab, through Panes;
    // a row a server sent that isn't one name is refused before any join.
    let d = tempfile::tempdir().unwrap();
    let panes = Panes::default();
    let at = "ssh://me@box.lan/srv";
    let done = server_tab(&panes, d.path(), at, &["a.txt", "b.txt", "x/y"]);
    panes
        .select(&tab(), SelectChange::Range { from: 0, to: 1 })
        .unwrap();
    let (address, names) = panes.remote_chosen(&tab(), done.generation, None).unwrap();
    assert_eq!(address, Address::parse(at).unwrap());
    assert_eq!(names, ["a.txt", "b.txt"]);
    // A server's rows have no paths on this PC: said as what works there.
    let refused = panes.chosen(&tab(), done.generation, None).unwrap_err();
    assert_eq!(refused.code, ErrorCode::Unsupported);
    assert!(refused.message.contains("F7"), "{}", refused.message);
    // From a listing that changed since: refused as on this PC.
    let stale = panes.remote_chosen(&tab(), done.generation + 9, None);
    assert_eq!(stale.unwrap_err().code, ErrorCode::Busy);
    panes.select(&tab(), SelectChange::All).unwrap();
    let bad = panes
        .remote_chosen(&tab(), done.generation, None)
        .unwrap_err();
    assert_eq!(bad.code, ErrorCode::Invalid);
    assert!(bad.message.contains("x/y"), "{}", bad.message);
}
