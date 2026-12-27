//! Retry as admin (Task 3.12, DESIGN §9.2): a step that failed for want of rights goes to
//! the elevated helper when the answer is Retry as admin, or at once in admin mode; a
//! refused UAC prompt asks again.

mod common;

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use common::{Recorder, ended};
use files_core::{ErrorCode, IpcError};
use files_ipc::{AdminDone, AdminRequest, admin_path};
use files_jobs::{
    Answer, AnswerDto, CopyJob, CopyMode, Elevator, JobProgress, JobState, Question, Queue,
};

/// Stands in for the helper: says whether admin mode is on, records each request and
/// answers it as told.
struct FakeHelper {
    on: bool,
    answer: Result<AdminDone, IpcError>,
    asked: Mutex<Vec<AdminRequest>>,
}

impl FakeHelper {
    fn new(on: bool, answer: Result<AdminDone, IpcError>) -> Arc<Self> {
        Arc::new(Self {
            on,
            answer,
            asked: Mutex::new(Vec::new()),
        })
    }

    fn asked(&self) -> Vec<AdminRequest> {
        self.asked.lock().unwrap().clone()
    }
}

impl Elevator for FakeHelper {
    fn is_on(&self) -> bool {
        self.on
    }

    fn run(&self, request: AdminRequest) -> Result<AdminDone, IpcError> {
        self.asked.lock().unwrap().push(request);
        self.answer.clone()
    }
}

/// Runs `job` on a queue with `helper`, answering its questions in turn.
fn finish(
    job: CopyJob,
    helper: Arc<FakeHelper>,
    answers: &[Answer],
) -> (JobProgress, Vec<Question>) {
    let queue = Queue::new(|_| false);
    queue.set_elevator(helper);
    let rec = Recorder::new();
    let id = queue.start(Box::new(job), rec.sink());
    let mut asked = Vec::new();
    let mut seq = 0;
    loop {
        let p = rec.wait_after(id, seq, |p| {
            p.state == JobState::WaitingForAnswer || ended(p.state)
        });
        if ended(p.state) {
            return (p, asked);
        }
        seq = p.seq;
        let question = p.question.expect("a waiting job has a question");
        let Some(&answer) = answers.get(asked.len()) else {
            panic!("the job asked one more question than expected: {question:?}");
        };
        asked.push(question);
        queue.answer(
            id,
            seq,
            AnswerDto {
                answer,
                for_all: false,
            },
        );
    }
}

/// `a.txt` to copy, and a read-only `a.txt` where it goes: replacing it is refused.
fn read_only_target(src: &Path, dst: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let (from, to) = (src.join("a.txt"), dst.join("a.txt"));
    fs::write(&from, "new").unwrap();
    fs::write(&to, "old").unwrap();
    let mut read_only = fs::metadata(&to).unwrap().permissions();
    read_only.set_readonly(true);
    fs::set_permissions(&to, read_only).unwrap();
    (from, to)
}

fn writable_again(path: &Path) {
    let mut writable = fs::metadata(path).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    writable.set_readonly(false);
    fs::set_permissions(path, writable).unwrap();
}

#[test]
fn retry_as_admin_sends_the_failed_step_to_the_helper() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (from, to) = read_only_target(src.path(), dst.path());
    let helper = FakeHelper::new(false, Ok(AdminDone::default()));

    let job = CopyJob::new(vec![from.clone()], dst.path().to_path_buf(), CopyMode::Copy);
    let (last, asked) = finish(
        job,
        helper.clone(),
        &[Answer::Replace, Answer::RetryAsAdmin],
    );

    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    match &asked[..] {
        [Question::Clash { .. }, Question::Failed { error, .. }] => {
            assert_eq!(error.code, ErrorCode::AccessDenied);
            assert!(error.admin_would_help);
        }
        other => panic!("asked {other:?}"),
    }
    assert_eq!(
        helper.asked(),
        vec![AdminRequest::Copy {
            from: admin_path(&from),
            to: admin_path(&to),
            replace: true,
        }]
    );
    assert_eq!(last.summary.map(|s| s.items_done), Some(1));
    writable_again(&to);
}

#[test]
fn in_admin_mode_a_failure_goes_to_the_helper_without_asking() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (from, to) = read_only_target(src.path(), dst.path());
    let helper = FakeHelper::new(true, Ok(AdminDone::default()));

    let job = CopyJob::new(vec![from], dst.path().to_path_buf(), CopyMode::Copy);
    let (last, asked) = finish(job, helper.clone(), &[Answer::Replace]);

    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(matches!(&asked[..], [Question::Clash { .. }]), "{asked:?}");
    assert_eq!(helper.asked().len(), 1);
    writable_again(&to);
}

#[test]
fn a_refused_prompt_asks_again_with_why() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (from, to) = read_only_target(src.path(), dst.path());
    let refused = IpcError::new(
        ErrorCode::AccessDenied,
        "Not done: administrator rights were refused.",
    )
    .admin_would_help();
    let helper = FakeHelper::new(false, Err(refused));

    let job = CopyJob::new(vec![from], dst.path().to_path_buf(), CopyMode::Copy);
    let (last, asked) = finish(
        job,
        helper,
        &[Answer::Replace, Answer::RetryAsAdmin, Answer::Skip],
    );

    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    match &asked[..] {
        [
            Question::Clash { .. },
            Question::Failed { .. },
            Question::Failed { error, .. },
        ] => {
            assert_eq!(
                error.message,
                "Not done: administrator rights were refused."
            );
        }
        other => panic!("asked {other:?}"),
    }
    assert_eq!(fs::read_to_string(&to).unwrap(), "old");
    writable_again(&to);
}
