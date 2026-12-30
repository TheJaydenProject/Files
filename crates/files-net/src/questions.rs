//! What a remote place asks the person (Part II net.dialog, which doubles as the question
//! queue): a new host key, a key's passphrase, a password, a server's own prompts, and a
//! clash on upload.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};

use crate::Secret;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// A server whose key Files has never seen: accept and remember it, or not.
    HostKey {
        host: String,
        port: u16,
        key_type: String,
        fingerprint: String,
    },
    /// The passphrase of an encrypted key file; `wrong` after a refused one.
    Passphrase { key_file: String, wrong: bool },
    /// The password for `user` on `host`; `wrong` after a refused one.
    Password {
        user: String,
        host: String,
        wrong: bool,
    },
    /// A server's own sign-in prompts (keyboard-interactive).
    Prompts {
        host: String,
        name: String,
        instructions: String,
        prompts: Vec<Prompt>,
    },
    /// The server's copy changed while you edited yours (DESIGN 9.4).
    UploadClash { name: String },
}

/// One of a server's prompts; `echo` false hides what is typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub text: String,
    pub echo: bool,
}

/// The person's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    /// A password or passphrase; `save` keeps it in Credential Manager once it works.
    Text {
        text: Secret,
        save: bool,
    },
    /// One answer per prompt, in order.
    Texts(Vec<Secret>),
    /// One of a clash's choices.
    Choice(ClashChoice),
    Cancel,
}

/// The upload clash's choices (DESIGN 9.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClashChoice {
    OverwriteTheirs,
    KeepBoth,
    DownloadTheirsAndCompare,
}

/// Who answers: the Connect dialog's queue in the app, a script in tests.
pub trait Questions: Send + Sync {
    fn ask(&self, question: Question) -> Pin<Box<dyn Future<Output = Answer> + Send + '_>>;
}

/// Hands a question to the window with its id; false when it couldn't be told.
pub type Tell = Arc<dyn Fn(u64, &Question) -> bool + Send + Sync>;

/// Told a question's id once it stops waiting (answered, cancelled, or its work gave up),
/// so every window showing it closes it.
pub type Closed = Arc<dyn Fn(u64) + Send + Sync>;

/// A question waiting for its answer.
struct Waiting {
    /// The window that asked, which alone may answer; None for a question any window may
    /// answer (the edit watch's).
    window: Option<String>,
    question: Question,
    answer: tokio::sync::oneshot::Sender<Answer>,
}

/// Questions waiting for a window's answer, by id: each one is told to its window, and
/// waits until that window answers it, closes, or the work stops waiting.
#[derive(Default)]
pub struct QuestionQueue {
    pending: Mutex<HashMap<u64, Waiting>>,
    next: AtomicU64,
    closed: Mutex<Option<Closed>>,
    /// The windows that closed, by label, until a window opens under that label again (the
    /// editor's always does, and the main window's can): a question asked for one
    /// meanwhile is cancelled at once (review G29). Always locked after `pending`.
    gone_windows: Mutex<HashSet<String>>,
}

impl QuestionQueue {
    pub fn new() -> Arc<QuestionQueue> {
        Arc::new(QuestionQueue::default())
    }

    /// Where the end of each question is told from now on.
    pub fn on_closed(&self, closed: Closed) {
        *lock(&self.closed) = Some(closed);
    }

    /// A `Questions` any window may answer, telling each question to `tell`.
    pub fn asker(self: &Arc<Self>, tell: Tell) -> Arc<dyn Questions> {
        self.asker_for(None, tell)
    }

    /// A `Questions` whose questions belong to `window` (None: any window's).
    pub fn asker_for(self: &Arc<Self>, window: Option<String>, tell: Tell) -> Arc<dyn Questions> {
        Arc::new(Asker {
            queue: Arc::clone(self),
            window,
            tell,
        })
    }

    /// Answers question `id`, whichever window asked; false when none waits under it.
    pub fn answer(&self, id: u64, answer: Answer) -> bool {
        match self.pending().remove(&id) {
            Some(waiting) => waiting.answer.send(answer).is_ok(),
            None => false,
        }
    }

    /// `window`'s answer to question `id`: false when none waits under it, or another
    /// window asked it.
    pub fn answer_from(&self, window: &str, id: u64, answer: Answer) -> bool {
        let mut pending = self.pending();
        let is_theirs = pending.get(&id).is_some_and(|w| is_for(w, window));
        if !is_theirs {
            return false;
        }
        pending
            .remove(&id)
            .is_some_and(|waiting| waiting.answer.send(answer).is_ok())
    }

    /// The questions waiting for `window`, oldest first: its own and any window's, for a
    /// window that loads (or loads again) while they wait.
    pub fn pending_for(&self, window: &str) -> Vec<(u64, Question)> {
        let mut waiting: Vec<(u64, Question)> = self
            .pending()
            .iter()
            .filter(|(_, w)| is_for(w, window))
            .map(|(id, w)| (*id, w.question.clone()))
            .collect();
        waiting.sort_by_key(|(id, _)| *id);
        waiting
    }

    /// Answers `window`'s own questions with Cancel, and any it asks later: it closed, so
    /// nobody will answer them.
    pub fn cancel_window(&self, window: &str) {
        // Under the questions' lock, so one asked meanwhile is cancelled here or refused
        // in ask, never left waiting.
        let mut pending = self.pending();
        lock(&self.gone_windows).insert(window.to_owned());
        // Dropping each sender answers its question as Cancel.
        pending.retain(|_, w| w.window.as_deref() != Some(window));
    }

    /// A window opened under `window`, a label a closed window may have had: questions
    /// asked for it wait for its answer again.
    pub fn window_opened(&self, window: &str) {
        lock(&self.gone_windows).remove(window);
    }

    /// Answers every waiting question with Cancel.
    pub fn cancel_all(&self) {
        self.pending().clear();
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, HashMap<u64, Waiting>> {
        lock(&self.pending)
    }

    fn tell_closed(&self, id: u64) {
        let closed = lock(&self.closed).clone();
        if let Some(closed) = closed {
            closed(id);
        }
    }
}

/// Whether `window` may see and answer this question.
fn is_for(waiting: &Waiting, window: &str) -> bool {
    waiting
        .window
        .as_deref()
        .is_none_or(|asked| asked == window)
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Asker {
    queue: Arc<QuestionQueue>,
    window: Option<String>,
    tell: Tell,
}

impl Questions for Asker {
    fn ask(&self, question: Question) -> Pin<Box<dyn Future<Output = Answer> + Send + '_>> {
        let id = self
            .queue
            .next
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        let (tx, rx) = tokio::sync::oneshot::channel();
        {
            let mut pending = self.queue.pending();
            let is_gone = self
                .window
                .as_ref()
                .is_some_and(|window| lock(&self.queue.gone_windows).contains(window));
            if is_gone {
                return Box::pin(async { Answer::Cancel });
            }
            pending.insert(
                id,
                Waiting {
                    window: self.window.clone(),
                    question: question.clone(),
                    answer: tx,
                },
            );
        }
        if !(self.tell)(id, &question) {
            // No window heard it: nobody will answer.
            self.queue.pending().remove(&id);
            return Box::pin(async { Answer::Cancel });
        }
        let open = Open {
            queue: Arc::clone(&self.queue),
            id,
        };
        Box::pin(async move {
            let _open = open;
            rx.await.unwrap_or(Answer::Cancel)
        })
    }
}

/// A question being waited on: however the wait ends (an answer, a closed window, or the
/// work dropping it), the question leaves the queue and every window is told.
struct Open {
    queue: Arc<QuestionQueue>,
    id: u64,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.queue.pending().remove(&self.id);
        self.queue.tell_closed(self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    fn passphrase() -> Question {
        Question::Passphrase {
            key_file: "id_ed25519".to_owned(),
            wrong: false,
        }
    }

    /// Waits, a bounded while, until something was told; a question never told fails the
    /// test instead of hanging it.
    async fn until_told<T>(told: &Mutex<Vec<T>>) {
        for _ in 0..10_000 {
            if !told.lock().unwrap().is_empty() {
                return;
            }
            tokio::task::yield_now().await;
        }
        panic!("the question was never told to the window");
    }

    #[test]
    fn a_question_waits_for_its_answer() {
        let queue = QuestionQueue::new();
        let told: Arc<Mutex<Vec<(u64, Question)>>> = Arc::default();
        let seen = told.clone();
        let asker = queue.asker(Arc::new(move |id, q: &Question| {
            seen.lock().unwrap().push((id, q.clone()));
            true
        }));
        runtime().block_on(async {
            let waiting = tokio::spawn(async move { asker.ask(passphrase()).await });
            until_told(&told).await;
            let (id, question) = told.lock().unwrap()[0].clone();
            assert_eq!(question, passphrase());
            // Another id answers nothing.
            assert!(!queue.answer(id + 100, Answer::No));
            assert!(queue.answer(id, Answer::Yes));
            assert_eq!(waiting.await.unwrap(), Answer::Yes);
            // Answered once only.
            assert!(!queue.answer(id, Answer::Yes));
        });
    }

    /// An asker whose told ids land in the returned list.
    fn told_to(
        queue: &Arc<QuestionQueue>,
        window: Option<&str>,
    ) -> (Arc<dyn Questions>, Arc<Mutex<Vec<u64>>>) {
        let told: Arc<Mutex<Vec<u64>>> = Arc::default();
        let seen = told.clone();
        let tell: Tell = Arc::new(move |id, _: &Question| {
            seen.lock().unwrap().push(id);
            true
        });
        (queue.asker_for(window.map(str::to_owned), tell), told)
    }

    #[test]
    fn a_question_is_answered_only_from_its_window_and_goes_when_that_window_does() {
        let queue = QuestionQueue::new();
        let (asker, told) = told_to(&queue, Some("w2"));
        runtime().block_on(async {
            let waiting = tokio::spawn(async move { asker.ask(passphrase()).await });
            until_told(&told).await;
            let id = told.lock().unwrap()[0];
            // Another window neither finds nor answers it.
            assert!(queue.pending_for("main").is_empty());
            assert!(!queue.answer_from("main", id, Answer::Yes));
            // Its own window, loading again, finds it waiting.
            assert_eq!(queue.pending_for("w2"), [(id, passphrase())]);
            // Closing that window answers it Cancel.
            queue.cancel_window("w2");
            assert_eq!(waiting.await.unwrap(), Answer::Cancel);
            assert!(queue.pending_for("w2").is_empty());
        });
    }

    #[test]
    fn a_question_for_every_window_is_listed_for_each_and_its_end_is_told() {
        let queue = QuestionQueue::new();
        let ended: Arc<Mutex<Vec<u64>>> = Arc::default();
        let ends = ended.clone();
        queue.on_closed(Arc::new(move |id| ends.lock().unwrap().push(id)));
        let (asker, told) = told_to(&queue, None);
        let rt = runtime();
        rt.block_on(async {
            let shared = asker.clone();
            let waiting = tokio::spawn(async move { shared.ask(passphrase()).await });
            until_told(&told).await;
            let id = told.lock().unwrap()[0];
            assert_eq!(queue.pending_for("main"), [(id, passphrase())]);
            assert_eq!(queue.pending_for("w2"), [(id, passphrase())]);
            // A window closing leaves it for the others; one of them answers it.
            queue.cancel_window("w2");
            assert!(queue.answer_from("main", id, Answer::Yes));
            assert_eq!(waiting.await.unwrap(), Answer::Yes);
            // Every window is told it ended, so the others close it.
            assert_eq!(ended.lock().unwrap().as_slice(), [id]);
        });
        // Work that stops waiting (a connect given up) ends its question too.
        rt.block_on(async {
            let waiting = tokio::spawn(async move { asker.ask(passphrase()).await });
            while told.lock().unwrap().len() < 2 {
                tokio::task::yield_now().await;
            }
            let id = told.lock().unwrap()[1];
            waiting.abort();
            let _ = waiting.await;
            assert!(queue.pending_for("main").is_empty());
            assert_eq!(ended.lock().unwrap().last(), Some(&id));
        });
    }

    #[test]
    fn a_window_opened_again_under_its_label_is_asked_again() {
        // The editor's window always comes back as "editor", and the main window's label
        // comes back when Files shows last time's windows again.
        let queue = QuestionQueue::new();
        let rt = runtime();
        queue.cancel_window("editor");
        let (late, _) = told_to(&queue, Some("editor"));
        assert_eq!(
            rt.block_on(late.ask(passphrase())),
            Answer::Cancel,
            "asked for the closed window: nobody will answer"
        );
        queue.window_opened("editor");
        let (asker, told) = told_to(&queue, Some("editor"));
        rt.block_on(async {
            let waiting = tokio::spawn(async move { asker.ask(passphrase()).await });
            until_told(&told).await;
            let id = told.lock().unwrap()[0];
            assert_eq!(queue.pending_for("editor"), [(id, passphrase())]);
            assert!(queue.answer_from("editor", id, Answer::Yes));
            assert_eq!(waiting.await.unwrap(), Answer::Yes);
        });
        // Closed once more, it is forgotten once more.
        queue.cancel_window("editor");
        assert_eq!(rt.block_on(late.ask(passphrase())), Answer::Cancel);
    }

    #[test]
    fn a_question_no_window_heard_and_a_cancelled_one_answer_cancel() {
        let queue = QuestionQueue::new();
        let deaf = queue.asker(Arc::new(|_, _: &Question| false));
        let rt = runtime();
        assert_eq!(rt.block_on(deaf.ask(passphrase())), Answer::Cancel);
        let told: Arc<Mutex<Vec<u64>>> = Arc::default();
        let seen = told.clone();
        let asker = queue.asker(Arc::new(move |id, _: &Question| {
            seen.lock().unwrap().push(id);
            true
        }));
        rt.block_on(async {
            let waiting = tokio::spawn(async move { asker.ask(passphrase()).await });
            until_told(&told).await;
            queue.cancel_all();
            assert_eq!(waiting.await.unwrap(), Answer::Cancel);
        });
        // Ids never repeat.
        assert!(told.lock().unwrap()[0] > 0);
    }
}
