//! The connections Files holds (DESIGN 6.1): one small tokio runtime of files-net's own,
//! and the live servers by `user@host:port`. The app's commands and listing threads are
//! plain threads; they wait here for work that runs on that runtime.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use files_core::{Address, ErrorCode, IpcError};
use files_win::RawEntry;

use crate::{Connection, DavClient, Questions, SecretStore, SftpClient, SshContext, SshSession};

/// A connected server: its SSH session, its SFTP session and its home folder.
pub struct LiveServer {
    pub key: String,
    pub session: SshSession,
    /// Opened again on the same session after a request was given up (`reopen_sftp`).
    sftp: Mutex<Arc<SftpClient>>,
    pub home: String,
    /// When it connected, in milliseconds since 1970.
    pub since_ms: i64,
    /// find over SSH on this connection (B-31): FIND_UNKNOWN until the probe has run,
    /// then FIND_WORKS, or FIND_OFF (refused, not a POSIX sh with GNU find, too slow, or
    /// too much) and folders go to SFTP.
    find: std::sync::atomic::AtomicU8,
}

const FIND_UNKNOWN: u8 = 0;
const FIND_WORKS: u8 = 1;
const FIND_OFF: u8 = 2;

impl LiveServer {
    /// The SFTP session requests go on now.
    pub fn sftp(&self) -> Arc<SftpClient> {
        Arc::clone(&lock(&self.sftp))
    }

    /// Opens a fresh SFTP session on the same signed-in connection, so a reply to a
    /// request that was given up mid-flight can never be taken for another's (review G32).
    pub async fn reopen_sftp(&self) -> Result<(), IpcError> {
        let fresh = SftpClient::open(&self.session).await?;
        *lock(&self.sftp) = Arc::new(fresh);
        Ok(())
    }
}

/// The name a live server is kept under: `user@host:port`, the host in lower case.
pub fn server_key(user: &str, host: &str, port: u16) -> String {
    format!("{user}@{}:{port}", host.to_ascii_lowercase())
}

/// A WebDAV server Files signed in to. HTTP keeps no session: "connected" means Files
/// may send it requests, with the sign-in that worked.
pub struct LiveDav {
    pub key: String,
    pub client: DavClient,
    /// When it connected, in milliseconds since 1970.
    pub since_ms: i64,
}

/// The name a WebDAV server is kept under: `https://user@host[:port]`, as its addresses
/// begin, the host in lower case.
pub fn dav_key(tls: bool, user: &str, host: &str, port: Option<u16>) -> String {
    Address::Dav {
        tls,
        user: user.to_owned(),
        host: host.to_ascii_lowercase(),
        port,
        path: "/".to_owned(),
    }
    .display()
    .trim_end_matches('/')
    .to_owned()
}

/// A live server: what listings and the edit round trip use.
#[derive(Clone)]
pub enum RemoteLink {
    Sftp(Arc<LiveServer>),
    Dav(Arc<LiveDav>),
}

/// The live connections and the runtime their work runs on.
pub struct Remotes {
    runtime: tokio::runtime::Runtime,
    servers: Mutex<HashMap<String, Arc<LiveServer>>>,
    davs: Mutex<HashMap<String, Arc<LiveDav>>>,
    /// `[net] find` (B-31): SFTP folders are listed with find over SSH first.
    find: std::sync::atomic::AtomicBool,
}

fn stopped() -> IpcError {
    IpcError::new(
        ErrorCode::Internal,
        "Files' network work stopped unexpectedly.",
    )
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Remotes {
    pub fn new() -> Result<Remotes, IpcError> {
        // Two threads carry every connection: the work is waiting on the network.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("files-net")
            .enable_all()
            .build()
            .map_err(|e| stopped().with_detail(e.to_string()))?;
        Ok(Remotes {
            runtime,
            servers: Mutex::new(HashMap::new()),
            davs: Mutex::new(HashMap::new()),
            find: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// Signs in to the WebDAV server of `at` (an `https://` or `http://` address), or hands
    /// back the live one already there.
    pub fn connect_dav(
        &self,
        at: &Address,
        secrets: Arc<dyn SecretStore>,
        ask: Arc<dyn Questions>,
    ) -> Result<Arc<LiveDav>, IpcError> {
        let Address::Dav {
            tls,
            user,
            host,
            port,
            path,
        } = at.clone()
        else {
            return Err(IpcError::new(
                ErrorCode::Unsupported,
                "That isn't a WebDAV address.",
            ));
        };
        if !user.is_empty()
            && let Some(live) = self.get_dav(&dav_key(tls, &user, &host, port))
        {
            return Ok(live);
        }
        let live = self.block_on(async move {
            let client = crate::dav::sign_in_dav(
                tls,
                &host,
                port,
                &user,
                &path,
                secrets.as_ref(),
                ask.as_ref(),
            )
            .await?;
            // Kept under the user that signed in, as the pane's address names it.
            Ok::<_, IpcError>(LiveDav {
                key: dav_key(tls, client.user(), &host, port),
                client,
                since_ms: now_ms(),
            })
        })??;
        let live = Arc::new(live);
        lock(&self.davs).insert(live.key.clone(), live.clone());
        Ok(live)
    }

    /// The WebDAV server kept as `key`, when Files is signed in to it.
    pub fn get_dav(&self, key: &str) -> Option<Arc<LiveDav>> {
        lock(&self.davs).get(key).cloned()
    }

    /// The live server kept as `key`, SFTP or WebDAV.
    pub fn link(&self, key: &str) -> Option<RemoteLink> {
        self.get(key)
            .map(RemoteLink::Sftp)
            .or_else(|| self.get_dav(key).map(RemoteLink::Dav))
    }

    /// Runs `work` on files-net's runtime and waits for it on this thread. It never
    /// calls block_on here, which would panic on a thread of another runtime.
    pub fn block_on<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> Result<T, IpcError> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        self.runtime.spawn(async move {
            let _ = tx.send(work.await);
        });
        rx.recv().map_err(|_| stopped())
    }

    /// Runs `work` as block_on does, telling `watch` every 100 ms the bytes `moved` counts
    /// so far; when `watch` answers false, the work is dropped where it waits and the
    /// answer is Cancelled. A job's thread reports a transfer's progress and stops it so.
    pub fn run_watched<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, IpcError>> + Send + 'static,
        moved: &std::sync::atomic::AtomicU64,
        watch: &mut dyn FnMut(u64) -> bool,
    ) -> Result<T, IpcError> {
        use std::sync::atomic::Ordering;
        use std::sync::mpsc::RecvTimeoutError;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let task = self.runtime.spawn(async move {
            let _ = tx.send(work.await);
        });
        loop {
            match rx.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(result) => {
                    watch(moved.load(Ordering::Relaxed));
                    return result;
                }
                Err(RecvTimeoutError::Timeout) => {
                    if !watch(moved.load(Ordering::Relaxed)) {
                        task.abort();
                        // Cancelled is said only once the work has stopped, so nothing it
                        // sent can land after (review G28).
                        let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
                        self.runtime.spawn(async move {
                            let _ = task.await;
                            let _ = done_tx.send(());
                        });
                        let _ = done_rx.recv_timeout(std::time::Duration::from_secs(10));
                        return Err(IpcError::new(ErrorCode::Cancelled, "Cancelled."));
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Err(stopped()),
            }
        }
    }

    /// Opens a fresh SFTP session for the server kept as `key`, after a request on it was
    /// given up mid-flight (review G32); a WebDAV server keeps no session.
    pub fn reopen_sftp(&self, key: &str) -> Result<(), IpcError> {
        let Some(live) = self.get(key) else {
            return Ok(());
        };
        self.block_on(async move { live.reopen_sftp().await })?
    }

    /// Connects to `connection`'s server, or hands back the live one already there.
    /// `[net] find` changed: SFTP folders are listed with find over SSH first, or not.
    pub fn set_find(&self, on: bool) {
        self.find.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn connect_ssh(
        &self,
        connection: Connection,
        ctx: Arc<SshContext>,
        ask: Arc<dyn Questions>,
    ) -> Result<Arc<LiveServer>, IpcError> {
        let port = connection.port.unwrap_or(22);
        if !connection.user.is_empty() {
            let key = server_key(&connection.user, &connection.host, port);
            if let Some(live) = self.get(&key) {
                return Ok(live);
            }
        }
        let live = self.block_on(async move {
            let session = crate::connect(&connection, &ctx, ask.as_ref()).await?;
            let sftp = SftpClient::open(&session).await?;
            let home = sftp.real_path("~").await?;
            // Kept under the name the pane's address uses, with the user that signed in.
            let key = server_key(session.user(), &connection.host, port);
            Ok::<_, IpcError>(LiveServer {
                key,
                session,
                sftp: Mutex::new(Arc::new(sftp)),
                home,
                since_ms: now_ms(),
                find: std::sync::atomic::AtomicU8::new(FIND_UNKNOWN),
            })
        })??;
        let live = Arc::new(live);
        lock(&self.servers).insert(live.key.clone(), live.clone());
        Ok(live)
    }

    /// The live server kept as `key`; None when there is none or it dropped.
    pub fn get(&self, key: &str) -> Option<Arc<LiveServer>> {
        let mut servers = lock(&self.servers);
        match servers.get(key) {
            Some(live) if live.session.is_closed() => {
                servers.remove(key);
                None
            }
            Some(live) => Some(live.clone()),
            None => None,
        }
    }

    /// Every live server, with when it connected.
    pub fn live(&self) -> Vec<(String, i64)> {
        let mut servers = lock(&self.servers);
        servers.retain(|_, live| !live.session.is_closed());
        let mut out: Vec<_> = servers
            .values()
            .map(|live| (live.key.clone(), live.since_ms))
            .collect();
        out.extend(
            lock(&self.davs)
                .values()
                .map(|live| (live.key.clone(), live.since_ms)),
        );
        out.sort();
        out
    }

    /// Ends the connection kept as `key`; false when there was none.
    pub fn disconnect(&self, key: &str) -> bool {
        // A WebDAV server holds no session: forgetting its sign-in is the disconnect.
        if lock(&self.davs).remove(key).is_some() {
            return true;
        }
        let Some(live) = lock(&self.servers).remove(key) else {
            return false;
        };
        // Said goodbye politely; dropping the last reference closes it either way.
        let _ = self.block_on(async move {
            let _ = live
                .session
                .handle
                .disconnect(russh::Disconnect::ByApplication, "", "en")
                .await;
        });
        true
    }

    /// Lists `path` on `server`, handing over each batch, until done or `cancel` is set;
    /// once it is set nothing more is handed over.
    pub fn list(
        &self,
        server: &Arc<LiveServer>,
        path: &str,
        cancel: &AtomicBool,
        on_batch: &mut dyn FnMut(Vec<RawEntry>),
    ) -> Result<(), IpcError> {
        self.list_with(RemoteLink::Sftp(server.clone()), path, cancel, on_batch)
    }

    fn list_with(
        &self,
        server: RemoteLink,
        path: &str,
        cancel: &AtomicBool,
        on_batch: &mut dyn FnMut(Vec<RawEntry>),
    ) -> Result<(), IpcError> {
        type Message = Result<Option<Vec<RawEntry>>, IpcError>;
        let (tx, rx) = std::sync::mpsc::channel::<Message>();
        let path = path.to_owned();
        let use_find = self.find.load(std::sync::atomic::Ordering::Relaxed);
        let task = self.runtime.spawn(async move {
            let batches = tx.clone();
            let mut hand_over = |batch| {
                let _ = batches.send(Ok(Some(batch)));
            };
            let result = match &server {
                RemoteLink::Sftp(live) => {
                    if use_find && let Some(entries) = list_with_find(live, &path).await {
                        hand_over(entries);
                        Ok(())
                    } else {
                        live.sftp().list(&path, &mut hand_over).await
                    }
                }
                RemoteLink::Dav(live) => live.client.list(&path, &mut hand_over).await,
            };
            let _ = tx.send(result.map(|()| None));
        });
        loop {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                task.abort();
                return Ok(());
            }
            match rx.recv_timeout(std::time::Duration::from_millis(50)) {
                Ok(Ok(Some(batch))) => on_batch(batch),
                Ok(Ok(None)) => return Ok(()),
                Ok(Err(e)) => return Err(e),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Err(stopped()),
            }
        }
    }
}

/// `path` listed with find over SSH (B-31), its entries as SFTP's listing gives them;
/// None to list it with SFTP instead. The connection is probed once first (13A fix X1);
/// a refusal, a failed probe, a server too slow to answer or an answer too big turns find
/// off for the connection (X10); any other failure sends only this folder to SFTP.
async fn list_with_find(live: &LiveServer, path: &str) -> Option<Vec<RawEntry>> {
    use std::sync::atomic::Ordering;
    let off = |why: &crate::Fallback| {
        live.find.store(FIND_OFF, Ordering::Relaxed);
        tracing::info!(
            ?why,
            "find over SSH is off for this connection; listing with SFTP"
        );
    };
    match live.find.load(Ordering::Relaxed) {
        FIND_OFF => return None,
        FIND_WORKS => {}
        _ => match crate::probe_find(&live.session).await {
            Ok(()) => live.find.store(FIND_WORKS, Ordering::Relaxed),
            Err(why) => {
                off(&why);
                return None;
            }
        },
    }
    let dir = live.sftp().real_path(path).await.ok()?;
    match crate::remote_find(&live.session, &dir).await {
        Ok(records) => Some(
            records
                .iter()
                .filter(|r| crate::is_one_name(&r.path))
                .map(crate::raw_entry)
                .collect(),
        ),
        Err(why) if why.is_for_the_connection() => {
            off(&why);
            None
        }
        Err(why) => {
            tracing::info!(
                ?why,
                "find over SSH didn't list the folder; listing with SFTP"
            );
            None
        }
    }
}

/// What a remote listing hands over (the app turns each into a listing event).
pub enum RemoteEvent {
    Batch(Vec<RawEntry>),
    /// The folder read again: the whole of it, replacing the cached rows.
    Replace(Vec<RawEntry>),
    Done,
    /// Its server isn't connected; Files connects only when asked.
    NotConnected,
    Failed(IpcError),
}

/// How a remote listing uses the cache (DESIGN 8.2 `[cache]`, `[net]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListingRules {
    /// `net.cache`: show and keep listings.
    pub use_cache: bool,
    /// `cache.trust_listing_seconds`: a listing this young is shown without asking the
    /// server; 0 always asks.
    pub trust_seconds: u32,
    /// Check now: ask the server whatever the listing's age.
    pub force_check: bool,
}

impl Remotes {
    /// Lists `path` on the server kept as `key`: the cached listing first, at once; then,
    /// when connected and the listing isn't young enough to trust, the server's, which
    /// replaces it and is kept. Never connects.
    #[allow(clippy::too_many_arguments)]
    pub fn list_cached(
        &self,
        cache: Option<&crate::NetCache>,
        key: &str,
        path: &str,
        rules: ListingRules,
        now_ms: i64,
        cancel: &AtomicBool,
        on_event: &mut dyn FnMut(RemoteEvent),
    ) {
        let cancelled = || cancel.load(std::sync::atomic::Ordering::Relaxed);
        let cache = cache.filter(|_| rules.use_cache);
        let cached = cache.and_then(|c| c.listing(key, path));
        let live = self.link(key);
        let shown = cached.is_some();
        if let Some(cached) = &cached {
            on_event(RemoteEvent::Batch(cached.entries.clone()));
        }
        let Some(live) = live else {
            on_event(RemoteEvent::NotConnected);
            return;
        };
        let is_young = cached.as_ref().is_some_and(|c| {
            rules.trust_seconds > 0
                && now_ms.saturating_sub(c.fetched_ms) < i64::from(rules.trust_seconds) * 1000
        });
        if shown {
            on_event(RemoteEvent::Done);
            if is_young && !rules.force_check {
                return;
            }
        }
        // From the server: streamed when nothing was shown, else gathered and swapped in.
        let mut all: Vec<RawEntry> = Vec::new();
        let result = self.list_with(live, path, cancel, &mut |batch| {
            all.extend(batch.iter().cloned());
            if !shown {
                on_event(RemoteEvent::Batch(batch));
            }
        });
        if cancelled() {
            return;
        }
        match result {
            Ok(()) => {
                if let Some(cache) = cache {
                    // A listing that can't be kept still shows; the next one tries again.
                    let _ = cache.store_listing(key, path, &all, now_ms);
                }
                on_event(if shown {
                    RemoteEvent::Replace(all)
                } else {
                    RemoteEvent::Done
                });
            }
            Err(e) => on_event(RemoteEvent::Failed(e)),
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use super::*;

    #[test]
    fn watched_work_reports_its_bytes_and_is_dropped_when_told_to_stop() {
        let remotes = Remotes::new().unwrap();
        let moved = Arc::new(AtomicU64::new(0));
        let counter = moved.clone();
        let mut seen = Vec::new();
        let done = remotes.run_watched(
            async move {
                for _ in 0..3 {
                    counter.fetch_add(10, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
                Ok::<_, IpcError>(7)
            },
            &moved,
            &mut |bytes| {
                seen.push(bytes);
                true
            },
        );
        assert_eq!(done.unwrap(), 7);
        assert!(seen.iter().any(|&b| b > 0), "{seen:?}");
        // Told to stop: the work is dropped where it waits, and never finishes.
        let finished = Arc::new(AtomicBool::new(false));
        let flag = finished.clone();
        let stopped = remotes.run_watched(
            async move {
                tokio::time::sleep(Duration::from_secs(30)).await;
                flag.store(true, Ordering::SeqCst);
                Ok::<_, IpcError>(())
            },
            &AtomicU64::new(0),
            &mut |_| false,
        );
        assert_eq!(stopped.unwrap_err().code, ErrorCode::Cancelled);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!finished.load(Ordering::SeqCst));
    }
}
