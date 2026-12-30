//! What a remote place asks the person (Part II net.dialog, which doubles as the question
//! queue): a new host key, a key's passphrase, a password, a server's own prompts, and a
//! clash on upload.

use std::collections::HashMap;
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

/// Questions waiting for the window's answer, by id: each one is told to the window, and
/// waits until `answer` names it.
#[derive(Default)]
pub struct QuestionQueue {
    pending: Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Answer>>>,
    next: AtomicU64,
}

impl QuestionQueue {
    pub fn new() -> Arc<QuestionQueue> {
        Arc::new(QuestionQueue::default())
    }

    /// A `Questions` that tells each question to `tell` and waits for its answer.
    pub fn asker(self: &Arc<Self>, tell: Tell) -> Arc<dyn Questions> {
        Arc::new(Asker {
            queue: Arc::clone(self),
            tell,
        })
    }

    /// Answers question `id`; false when no question waits under it.
    pub fn answer(&self, id: u64, answer: Answer) -> bool {
        match self.pending().remove(&id) {
            Some(waiting) => waiting.send(answer).is_ok(),
            None => false,
        }
    }

    /// Answers every waiting question with Cancel.
    pub fn cancel_all(&self) {
        // Dropping each sender answers its question as Cancel.
        self.pending().clear();
    }

    fn pending(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<u64, tokio::sync::oneshot::Sender<Answer>>> {
        self.pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

struct Asker {
    queue: Arc<QuestionQueue>,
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
        self.queue.pending().insert(id, tx);
        if !(self.tell)(id, &question) {
            // No window heard it: nobody will answer.
            self.queue.pending().remove(&id);
            return Box::pin(async { Answer::Cancel });
        }
        Box::pin(async move { rx.await.unwrap_or(Answer::Cancel) })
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
