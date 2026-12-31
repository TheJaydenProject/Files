//! An in-process SSH and SFTP server for files-net's tests (DESIGN NFR-11: "in-process
//! SFTP test server with injected delay"): a temp folder served over SFTP on 127.0.0.1,
//! behind a relay that can add latency each way or cut the connection part way. Nothing
//! here reaches any other machine.
#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use files_core::IpcError;
use files_net::{
    Answer, ConnKind, Connection, CredentialStore, Question, Questions, Secret, SecretStore,
};
use russh::keys::ssh_key::private::{Ed25519Keypair, KeypairData};
use russh::keys::ssh_key::{PrivateKey, PublicKey};
use russh::server::{self, Auth, Msg, Session};
use russh::{Channel, ChannelId, ChannelMsg, MethodKind, MethodSet};
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, FileMode, Handle, Name, OpenFlags, Packet, Status,
    StatusCode, Version,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An Ed25519 key made from one byte, so a test's keys are the same on every run.
pub fn key_from_seed(seed: u8) -> PrivateKey {
    PrivateKey::new(
        KeypairData::from(Ed25519Keypair::from_seed(&[seed; 32])),
        "files-test",
    )
    .unwrap()
}

/// A fresh ECDSA P-256 key: a host key of another type than the Ed25519 ones.
pub fn ecdsa_key() -> PrivateKey {
    PrivateKey::random(
        &mut rand::rng(),
        russh::keys::Algorithm::Ecdsa {
            curve: russh::keys::EcdsaCurve::NistP256,
        },
    )
    .unwrap()
}

/// What the server accepts and how it behaves.
#[derive(Clone)]
pub struct ServerOptions {
    /// Password sign-in with this password.
    pub password: Option<String>,
    /// Key sign-in with this key.
    pub client_key: Option<PublicKey>,
    /// Keyboard-interactive sign-in: one hidden prompt, answered with this.
    pub prompt_answer: Option<String>,
    /// Added by the relay to every chunk, each way.
    pub delay: Option<Duration>,
    /// Offer posix-rename@openssh.com.
    pub posix_rename: bool,
    /// Entries per READDIR reply, as OpenSSH's sftp-server sends about 100.
    pub readdir_batch: usize,
    /// What an exec request for find gets (B-31).
    pub find: FindMode,
}

/// How the server answers `find ... -printf` on an exec channel.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FindMode {
    /// No commands for this sign-in: the exec request fails.
    Refused,
    /// A POSIX sh and GNU find: the records -printf writes.
    Gnu,
    /// BusyBox find: no -printf, exit 1.
    BusyBox,
    /// A login shell that isn't sh (fish): sh's quoting is a syntax error to it.
    Fish,
    /// A key forced to sftp-server: the command is taken and nothing ever comes back.
    Silent,
    /// GNU find that leaves out the folder's own record, as a broken or lying one might.
    NoFolderRecord,
    /// GNU find on a slow disk: a listing's first byte comes after the probe's limit.
    SlowListing,
}

/// The probe Files sends before any folder (13A fix X1); only a POSIX sh with GNU find
/// answers PROBE_ANSWER.
const PROBE: &str = r"printf '%s\0' 'a'\''b\' && find / -maxdepth 0 -printf '%y\0'";
const PROBE_ANSWER: &[u8] = b"a'b\\\0d\0";
/// The listing Files sends: the folder comes on stdin, NUL-terminated.
const LIST: &str = r#"xargs -0 sh -c 'exec find -H "$1" -mindepth 0 -maxdepth 1 -printf "%y\t%Y\t%s\t%T@\t%P\0"' sh"#;

impl Default for ServerOptions {
    fn default() -> Self {
        ServerOptions {
            password: Some("secret-pw".to_owned()),
            client_key: None,
            prompt_answer: None,
            delay: None,
            posix_rename: true,
            readdir_batch: 100,
            find: FindMode::Refused,
        }
    }
}

struct State {
    host_key: Mutex<PrivateKey>,
    /// Keys the server offers as well as its own.
    extra_keys: Mutex<Vec<PrivateKey>>,
    options: ServerOptions,
    root: PathBuf,
    file_bytes_sent: AtomicU64,
    /// Client-to-server bytes after which the relay cuts the connection, once.
    cut_after: Mutex<Option<u64>>,
    sent_up: AtomicU64,
    /// SFTP requests answered, of each kind.
    requests: Mutex<HashMap<&'static str, u64>>,
    /// Exec requests answered.
    execs: AtomicU64,
    /// Where direct-tcpip channels were asked to reach (`host:port`), in order.
    forwards: Mutex<Vec<String>>,
    /// Every exec request's text, in order, and what each listing command read on stdin.
    exec_texts: Mutex<Vec<String>>,
    stdins: Mutex<Vec<Vec<u8>>>,
    /// Channels taken and never answered (FindMode::Silent), kept open.
    silent: Mutex<Vec<Channel<Msg>>>,
}

/// A running server; dropped, it stops taking connections.
pub struct TestServer {
    /// The relay's address, where clients connect.
    pub addr: SocketAddr,
    /// The folder `/` stands for.
    pub root: PathBuf,
    /// The temp folder behind `root`, when the server made its own.
    _temp: Option<tempfile::TempDir>,
    state: Arc<State>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

impl TestServer {
    /// A server of a fresh temp folder, on a free port.
    pub async fn start(options: ServerOptions) -> TestServer {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        let mut server = TestServer::start_serving(options, root, 0).await;
        server._temp = Some(temp);
        server
    }

    /// A server of `root` on 127.0.0.1:`port` (0: a free one).
    pub async fn start_serving(options: ServerOptions, root: PathBuf, port: u16) -> TestServer {
        let state = Arc::new(State {
            host_key: Mutex::new(key_from_seed(200)),
            extra_keys: Mutex::new(Vec::new()),
            options,
            root: root.clone(),
            file_bytes_sent: AtomicU64::new(0),
            cut_after: Mutex::new(None),
            sent_up: AtomicU64::new(0),
            requests: Mutex::new(HashMap::new()),
            execs: AtomicU64::new(0),
            forwards: Mutex::new(Vec::new()),
            exec_texts: Mutex::new(Vec::new()),
            stdins: Mutex::new(Vec::new()),
            silent: Mutex::new(Vec::new()),
        });
        let inner = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let inner_addr = inner.local_addr().unwrap();
        let outer = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
        let addr = outer.local_addr().unwrap();
        let ssh_state = state.clone();
        let ssh = tokio::spawn(async move {
            while let Ok((socket, _)) = inner.accept().await {
                let config = Arc::new(config_of(&ssh_state));
                let handler = Conn {
                    state: ssh_state.clone(),
                    channels: HashMap::new(),
                };
                tokio::spawn(async move {
                    if let Ok(running) = server::run_stream(config, socket, handler).await {
                        let _ = running.await;
                    }
                });
            }
        });
        let relay_state = state.clone();
        let relay = tokio::spawn(async move {
            while let Ok((client, _)) = outer.accept().await {
                let state = relay_state.clone();
                tokio::spawn(async move {
                    if let Ok(server) = TcpStream::connect(inner_addr).await {
                        relay_one(client, server, state).await;
                    }
                });
            }
        });
        TestServer {
            addr,
            root,
            _temp: None,
            state,
            tasks: vec![ssh, relay],
        }
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// How many exec requests the server answered.
    pub fn exec_count(&self) -> u64 {
        self.state.execs.load(Ordering::SeqCst)
    }

    /// Every exec request's text, in order.
    pub fn exec_texts(&self) -> Vec<String> {
        lock(&self.state.exec_texts).clone()
    }

    /// What each listing command read on stdin, in order.
    pub fn stdins(&self) -> Vec<Vec<u8>> {
        lock(&self.state.stdins).clone()
    }

    /// Where clients asked this server to forward (`host:port`), as a jump host.
    pub fn forwards(&self) -> Vec<String> {
        lock(&self.state.forwards).clone()
    }

    pub fn host_key(&self) -> PublicKey {
        lock(&self.state.host_key).public_key().clone()
    }

    /// The server is rebuilt (or someone sits in the middle): later connections see
    /// another key.
    pub fn swap_host_key(&self) {
        *lock(&self.state.host_key) = key_from_seed(201);
    }

    /// The server comes back with a key of another type (ECDSA P-256) only.
    pub fn swap_host_key_to_ecdsa(&self) {
        *lock(&self.state.host_key) = ecdsa_key();
    }

    /// The server offers `key` as well as its own, for the client to choose between.
    pub fn offer_also(&self, key: PrivateKey) {
        lock(&self.state.extra_keys).push(key);
    }

    /// File bytes sent in READ replies so far.
    pub fn file_bytes_sent(&self) -> u64 {
        self.state.file_bytes_sent.load(Ordering::SeqCst)
    }

    /// Cuts the next connection after `bytes` more bytes from the client.
    pub fn cut_after_upload(&self, bytes: u64) {
        self.state.sent_up.store(0, Ordering::SeqCst);
        *lock(&self.state.cut_after) = Some(bytes);
    }

    /// How many SFTP requests of `kind` ("readdir", "read", ...) were answered.
    pub fn requests(&self, kind: &str) -> u64 {
        lock(&self.state.requests).get(kind).copied().unwrap_or(0)
    }

    /// A connection to this server as `user`, by address and port.
    pub fn connection(&self, user: &str) -> Connection {
        Connection {
            user: user.to_owned(),
            ..TestServer::connection_to(self.port())
        }
    }

    /// A connection to whatever listens on 127.0.0.1:`port`.
    pub fn connection_to(port: u16) -> Connection {
        Connection {
            id: "test".to_owned(),
            kind: ConnKind::Ssh,
            name: "test server".to_owned(),
            host: "127.0.0.1".to_owned(),
            user: String::new(),
            port: Some(port),
            path: None,
            options: Default::default(),
        }
    }

    /// The local path of `/name`.
    pub fn path(&self, name: &str) -> PathBuf {
        self.root.join(name.trim_start_matches('/'))
    }
}

/// A link on the test server: a junction, which it reports as a link (as a real server
/// reports a symbolic link).
#[allow(dead_code)]
pub fn junction(at: &Path, to: &Path) {
    // cmd reads a "/" inside a path as a switch.
    let windows_path = |p: &Path| p.to_string_lossy().replace('/', "\\");
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(windows_path(at))
        .arg(windows_path(to))
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

fn config_of(state: &State) -> server::Config {
    let mut methods = Vec::new();
    if state.options.client_key.is_some() {
        methods.push(MethodKind::PublicKey);
    }
    if state.options.password.is_some() {
        methods.push(MethodKind::Password);
    }
    if state.options.prompt_answer.is_some() {
        methods.push(MethodKind::KeyboardInteractive);
    }
    let mut config = server::Config::default();
    config.methods = MethodSet::from(methods.as_slice());
    config.auth_rejection_time = Duration::from_millis(5);
    config.auth_rejection_time_initial = Some(Duration::ZERO);
    config.keys = vec![lock(&state.host_key).clone()];
    config.keys.extend(lock(&state.extra_keys).iter().cloned());
    config.inactivity_timeout = Some(Duration::from_secs(120));
    config
}

/// Relays one connection both ways, adding the delay and cutting when told.
async fn relay_one(client: TcpStream, server: TcpStream, state: Arc<State>) {
    let delay = state.options.delay;
    let (client_read, client_write) = client.into_split();
    let (server_read, server_write) = server.into_split();
    let up = tokio::spawn(pump(client_read, server_write, delay, Some(state.clone())));
    let down = tokio::spawn(pump(server_read, client_write, delay, None));
    // Whichever side ends first ends both: a cut closes the whole connection.
    tokio::select! {
        _ = up => {}
        _ = down => {}
    }
}

/// Copies `from` to `to`, each chunk `delay` late (pipelined, so latency doesn't cut the
/// throughput); counting toward a cut when `cut` is given.
async fn pump(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    delay: Option<Duration>,
    cut: Option<Arc<State>>,
) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(tokio::time::Instant, Vec<u8>)>();
    let writer = tokio::spawn(async move {
        while let Some((due, bytes)) = rx.recv().await {
            tokio::time::sleep_until(due).await;
            if to.write_all(&bytes).await.is_err() {
                break;
            }
        }
        let _ = to.shutdown().await;
    });
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        let n = match from.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        if let Some(state) = &cut {
            let total = state.sent_up.fetch_add(n as u64, Ordering::SeqCst) + n as u64;
            let mut cut_after = lock(&state.cut_after);
            if cut_after.is_some_and(|limit| total >= limit) {
                *cut_after = None;
                writer.abort();
                return;
            }
        }
        let due = tokio::time::Instant::now() + delay.unwrap_or_default();
        if tx.send((due, buffer[..n].to_vec())).is_err() {
            break;
        }
    }
    drop(tx);
    let _ = writer.await;
}

struct Conn {
    state: Arc<State>,
    channels: HashMap<ChannelId, Channel<Msg>>,
}

impl Conn {
    /// A refusal that keeps every method on offer, as OpenSSH's server does, so a wrong
    /// password can be followed by another try.
    fn reject(&self) -> Auth {
        Auth::Reject {
            proceed_with_methods: Some(config_of(&self.state).methods),
            partial_success: false,
        }
    }
}

impl server::Handler for Conn {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(
            if self.state.options.password.as_deref() == Some(password) {
                Auth::Accept
            } else {
                self.reject()
            },
        )
    }

    async fn auth_publickey(
        &mut self,
        _user: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        // The key as sent has no comment: compare the key itself.
        let wanted = self
            .state
            .options
            .client_key
            .as_ref()
            .map(PublicKey::key_data);
        Ok(if wanted == Some(key.public_key.key_data()) {
            Auth::Accept
        } else {
            self.reject()
        })
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _user: &str,
        _submethods: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        let Some(expected) = self.state.options.prompt_answer.clone() else {
            return Ok(Auth::reject());
        };
        match response {
            None => Ok(Auth::Partial {
                name: "Test sign-in".into(),
                instructions: "Answer the question.".into(),
                prompts: vec![("Code: ".into(), false)].into(),
            }),
            Some(mut answers) => Ok(
                if answers
                    .next()
                    .is_some_and(|a| a.as_ref() == expected.as_bytes())
                {
                    Auth::Accept
                } else {
                    Auth::reject()
                },
            ),
        }
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    /// A jump host (B-32): the channel carries a TCP connection to the next hop.
    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        lock(&self.state.forwards).push(format!("{host_to_connect}:{port_to_connect}"));
        let Ok(port) = u16::try_from(port_to_connect) else {
            return Ok(());
        };
        let Ok(mut next) = TcpStream::connect((host_to_connect, port)).await else {
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move {
            let mut stream = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut stream, &mut next).await;
        });
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel_id: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let channel = self.channels.remove(&channel_id);
        self.state.execs.fetch_add(1, Ordering::SeqCst);
        let command = String::from_utf8_lossy(data).into_owned();
        lock(&self.state.exec_texts).push(command.clone());
        let mode = self.state.options.find;
        if mode == FindMode::Refused {
            session.channel_failure(channel_id)?;
            return Ok(());
        }
        session.channel_success(channel_id)?;
        if mode == FindMode::Silent {
            // Taken, never answered: the channel stays open.
            if let Some(channel) = channel {
                lock(&self.state.silent).push(channel);
            }
            return Ok(());
        }
        if command == LIST
            && let Some(mut channel) = channel
        {
            // The folder comes on stdin, NUL-terminated; answered once it has.
            let state = self.state.clone();
            tokio::spawn(async move {
                let mut stdin = Vec::new();
                while let Some(message) = channel.wait().await {
                    match message {
                        ChannelMsg::Data { data } => {
                            stdin.extend_from_slice(&data);
                            if stdin.contains(&0) {
                                break;
                            }
                        }
                        ChannelMsg::Eof | ChannelMsg::Close => break,
                        _ => {}
                    }
                }
                lock(&state.stdins).push(stdin.clone());
                let dir = String::from_utf8_lossy(stdin.split(|&b| b == 0).next().unwrap_or(&[]))
                    .into_owned();
                // A broken find that answers nothing at all, exit 0.
                let output = if state.options.find == FindMode::NoFolderRecord {
                    Vec::new()
                } else {
                    gnu_find_h(&state.root, &dir, true)
                };
                if state.options.find == FindMode::SlowListing {
                    // Past the probe's first-byte limit (5 s): a listing has the whole
                    // answer's time (13A second round, Y6).
                    tokio::time::sleep(Duration::from_secs(6)).await;
                }
                for part in output.chunks(32 * 1024) {
                    let _ = channel.data(part).await;
                }
                let _ = channel.exit_status(0).await;
                let _ = channel.eof().await;
                let _ = channel.close().await;
            });
            return Ok(());
        }
        let (output, code) = match (mode, command.as_str()) {
            (FindMode::Gnu | FindMode::NoFolderRecord | FindMode::SlowListing, PROBE) => {
                (PROBE_ANSWER.to_vec(), 0)
            }
            (FindMode::BusyBox, PROBE) => {
                session.extended_data(channel_id, 1, b"find: unrecognized: -printf\n".to_vec())?;
                (b"a'b\\\0".to_vec(), 1)
            }
            (FindMode::Fish, _) => {
                let said = b"fish: Unexpected end of string, quotes are not balanced\n";
                session.extended_data(channel_id, 1, said.to_vec())?;
                (Vec::new(), 127)
            }
            // The command Files sent before the probe (13A as first built), run as GNU find
            // runs it: a folder that is a link prints nothing without -H.
            (FindMode::Gnu, _) if find_dir(&command).is_some() => {
                let dir = find_dir(&command).unwrap_or_default();
                (gnu_find(&self.state.root, &dir), 0)
            }
            _ => {
                session.extended_data(channel_id, 1, b"find: unrecognized: -printf\n".to_vec())?;
                (Vec::new(), 1)
            }
        };
        // In parts, as a server's channel window sends them.
        for part in output.chunks(32 * 1024) {
            session.data(channel_id, part.to_vec())?;
        }
        session.exit_status_request(channel_id, code)?;
        session.eof(channel_id)?;
        session.close(channel_id)?;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel_id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        match (name, self.channels.remove(&channel_id)) {
            ("sftp", Some(channel)) => {
                session.channel_success(channel_id)?;
                russh_sftp::server::run(channel.into_stream(), Sftp::new(self.state.clone())).await;
            }
            _ => session.channel_failure(channel_id)?,
        }
        Ok(())
    }
}

/// SFTP over the server's root folder.
struct Sftp {
    state: Arc<State>,
    next: u64,
    dirs: HashMap<String, VecDeque<File>>,
    files: HashMap<String, fs::File>,
}

impl Sftp {
    fn new(state: Arc<State>) -> Sftp {
        Sftp {
            state,
            next: 0,
            dirs: HashMap::new(),
            files: HashMap::new(),
        }
    }

    fn count(&self, kind: &'static str) {
        *lock(&self.state.requests).entry(kind).or_default() += 1;
    }

    /// `path` on the server as a local path under the root; `..` never leaves it.
    fn local(&self, path: &str) -> PathBuf {
        let mut out = self.state.root.clone();
        for part in normalize(path).split('/').filter(|p| !p.is_empty()) {
            out.push(part);
        }
        out
    }

    fn handle(&mut self) -> String {
        self.next += 1;
        format!("h{}", self.next)
    }
}

/// An absolute server path with `.` and `..` resolved.
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    format!("/{}", parts.join("/"))
}

fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "Ok".to_owned(),
        language_tag: "en-US".to_owned(),
    }
}

fn status_of(e: &std::io::Error) -> StatusCode {
    match e.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

fn attrs_of(meta: &fs::Metadata) -> FileAttributes {
    let secs = |t: std::io::Result<SystemTime>| {
        t.ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| u32::try_from(d.as_secs()).unwrap_or(u32::MAX))
    };
    let mut attrs = FileAttributes {
        size: Some(meta.len()),
        permissions: Some(if meta.is_dir() { 0o755 } else { 0o644 }),
        mtime: secs(meta.modified()),
        atime: secs(meta.accessed()),
        ..FileAttributes::empty()
    };
    // A link (here a junction, as a test makes it) is a link, as on a real server.
    attrs.set_type(if is_link(meta) {
        FileMode::LNK
    } else if meta.is_dir() {
        FileMode::DIR
    } else {
        FileMode::REG
    });
    attrs
}

fn is_link(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::FileTypeExt;
    let kind = meta.file_type();
    kind.is_symlink() || kind.is_symlink_dir() || kind.is_symlink_file()
}

/// The two strings of a posix-rename request.
fn two_strings(data: &[u8]) -> Option<(String, String)> {
    let take = |at: usize| -> Option<(String, usize)> {
        let len = u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize;
        let text = std::str::from_utf8(data.get(at + 4..at + 4 + len)?).ok()?;
        Some((text.to_owned(), at + 4 + len))
    };
    let (a, next) = take(0)?;
    let (b, _) = take(next)?;
    Some((a, b))
}

impl russh_sftp::server::Handler for Sftp {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(
        &mut self,
        _version: u32,
        _extensions: HashMap<String, String>,
    ) -> Result<Version, Self::Error> {
        let mut version = Version::new();
        if self.state.options.posix_rename {
            version
                .extensions
                .insert("posix-rename@openssh.com".to_owned(), "1".to_owned());
        }
        Ok(version)
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, Self::Error> {
        self.count("realpath");
        Ok(Name {
            id,
            files: vec![File::dummy(normalize(&path))],
        })
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, Self::Error> {
        self.count("opendir");
        let dir = self.local(&path);
        let mut files = VecDeque::new();
        for entry in fs::read_dir(&dir).map_err(|e| status_of(&e))? {
            let entry = entry.map_err(|e| status_of(&e))?;
            let meta = entry.metadata().map_err(|e| status_of(&e))?;
            files.push_back(File::new(
                entry.file_name().to_string_lossy().into_owned(),
                attrs_of(&meta),
            ));
        }
        let handle = self.handle();
        self.dirs.insert(handle.clone(), files);
        Ok(Handle {
            id,
            handle: handle.into(),
        })
    }

    async fn readdir(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
    ) -> Result<Name, Self::Error> {
        self.count("readdir");
        let key = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        let batch = self.state.options.readdir_batch.max(1);
        let files = self.dirs.get_mut(&key).ok_or(StatusCode::Failure)?;
        if files.is_empty() {
            return Err(StatusCode::Eof);
        }
        let n = batch.min(files.len());
        Ok(Name {
            id,
            files: files.drain(..n).collect(),
        })
    }

    async fn close(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
    ) -> Result<Status, Self::Error> {
        let key = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        self.dirs.remove(&key);
        self.files.remove(&key);
        Ok(ok(id))
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        pflags: OpenFlags,
        _attrs: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        self.count("open");
        let path = self.local(&filename);
        let file = fs::OpenOptions::from(pflags)
            .open(&path)
            .map_err(|e| status_of(&e))?;
        let handle = self.handle();
        self.files.insert(handle.clone(), file);
        Ok(Handle {
            id,
            handle: handle.into(),
        })
    }

    async fn read(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        self.count("read");
        let key = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        let file = self.files.get_mut(&key).ok_or(StatusCode::Failure)?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| status_of(&e))?;
        let mut data = vec![0u8; len as usize];
        let mut filled = 0;
        while filled < data.len() {
            let n = file.read(&mut data[filled..]).map_err(|e| status_of(&e))?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        if filled == 0 {
            return Err(StatusCode::Eof);
        }
        data.truncate(filled);
        self.state
            .file_bytes_sent
            .fetch_add(filled as u64, Ordering::SeqCst);
        Ok(Data { id, data })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        self.count("write");
        let key = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        let file = self.files.get_mut(&key).ok_or(StatusCode::Failure)?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| status_of(&e))?;
        file.write_all(&data).map_err(|e| status_of(&e))?;
        Ok(ok(id))
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        self.count("stat");
        let meta = fs::metadata(self.local(&path)).map_err(|e| status_of(&e))?;
        Ok(Attrs {
            id,
            attrs: attrs_of(&meta),
        })
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        self.count("lstat");
        // The link itself, never what it points at.
        let meta = fs::symlink_metadata(self.local(&path)).map_err(|e| status_of(&e))?;
        Ok(Attrs {
            id,
            attrs: attrs_of(&meta),
        })
    }

    async fn fstat(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
    ) -> Result<Attrs, Self::Error> {
        let key = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        let file = self.files.get(&key).ok_or(StatusCode::Failure)?;
        let meta = file.metadata().map_err(|e| status_of(&e))?;
        Ok(Attrs {
            id,
            attrs: attrs_of(&meta),
        })
    }

    async fn setstat(
        &mut self,
        id: u32,
        path: String,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        if let Some(mtime) = attrs.mtime {
            let file = fs::OpenOptions::new()
                .write(true)
                .open(self.local(&path))
                .map_err(|e| status_of(&e))?;
            file.set_modified(UNIX_EPOCH + Duration::from_secs(u64::from(mtime)))
                .map_err(|e| status_of(&e))?;
        }
        Ok(ok(id))
    }

    async fn remove(&mut self, id: u32, filename: String) -> Result<Status, Self::Error> {
        self.count("remove");
        let path = self.local(&filename);
        // Unlinking a link removes the link alone; Windows takes a junction away as a
        // folder, never what it points at.
        let meta = fs::symlink_metadata(&path).map_err(|e| status_of(&e))?;
        let removed = if std::os::windows::fs::FileTypeExt::is_symlink_dir(&meta.file_type()) {
            fs::remove_dir(&path)
        } else {
            fs::remove_file(&path)
        };
        removed.map_err(|e| status_of(&e))?;
        Ok(ok(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        fs::create_dir(self.local(&path)).map_err(|e| status_of(&e))?;
        Ok(ok(id))
    }

    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, Self::Error> {
        self.count("rmdir");
        let local = self.local(&path);
        // A real server's rmdir refuses a link (it isn't a folder).
        let meta = fs::symlink_metadata(&local).map_err(|e| status_of(&e))?;
        if is_link(&meta) {
            return Err(StatusCode::Failure);
        }
        fs::remove_dir(&local).map_err(|e| status_of(&e))?;
        Ok(ok(id))
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: String,
        newpath: String,
    ) -> Result<Status, Self::Error> {
        self.count("rename");
        let to = self.local(&newpath);
        // SFTP version 3: a rename never replaces.
        if to.exists() {
            return Err(StatusCode::Failure);
        }
        fs::rename(self.local(&oldpath), to).map_err(|e| status_of(&e))?;
        Ok(ok(id))
    }

    async fn extended(
        &mut self,
        id: u32,
        request: String,
        data: Vec<u8>,
    ) -> Result<Packet, Self::Error> {
        if request != "posix-rename@openssh.com" || !self.state.options.posix_rename {
            return Err(StatusCode::OpUnsupported);
        }
        self.count("posix-rename");
        let (from, to) = two_strings(&data).ok_or(StatusCode::BadMessage)?;
        fs::rename(self.local(&from), self.local(&to)).map_err(|e| status_of(&e))?;
        Ok(Packet::Status(ok(id)))
    }
}

/// Answers questions from a script, in order, and keeps what was asked; Cancel once the
/// script runs out.
pub struct Script {
    answers: Mutex<VecDeque<Answer>>,
    asked: Mutex<Vec<Question>>,
}

impl Script {
    pub fn new(answers: Vec<Answer>) -> Arc<Script> {
        Arc::new(Script {
            answers: Mutex::new(answers.into()),
            asked: Mutex::new(Vec::new()),
        })
    }

    pub fn asked(&self) -> Vec<Question> {
        lock(&self.asked).clone()
    }
}

impl Questions for Script {
    fn ask(
        &self,
        question: Question,
    ) -> Pin<Box<dyn std::future::Future<Output = Answer> + Send + '_>> {
        lock(&self.asked).push(question);
        let answer = lock(&self.answers).pop_front().unwrap_or(Answer::Cancel);
        Box::pin(async move { answer })
    }
}

pub fn password(text: &str, save: bool) -> Answer {
    Answer::Text {
        text: Secret::new(text),
        save,
    }
}

/// Credential Manager under a test-only prefix (the app id, `.test.` and this run's own
/// part), forgetting everything it saved when dropped. The owner's own entries are never
/// read or touched.
pub struct TestSecrets {
    store: CredentialStore,
    saved: Mutex<Vec<String>>,
}

impl TestSecrets {
    pub fn new() -> Arc<TestSecrets> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        Arc::new(TestSecrets {
            store: CredentialStore::with_prefix(format!(
                "io.github.thejaydenproject.files.test.{}.{nanos}",
                std::process::id()
            )),
            saved: Mutex::new(Vec::new()),
        })
    }
}

impl SecretStore for TestSecrets {
    fn load(&self, connection: &Connection) -> Result<Option<Secret>, IpcError> {
        self.store.load(connection)
    }

    fn save(&self, connection: &Connection, secret: &Secret) -> Result<(), IpcError> {
        lock(&self.saved).push(self.store.target(connection));
        self.store.save(connection, secret)
    }
}

impl Drop for TestSecrets {
    fn drop(&mut self) {
        for target in lock(&self.saved).iter() {
            let _ = files_net::delete_secret(target);
        }
    }
}

/// A fresh home folder with `key` written as `.ssh/id_ed25519`, encrypted when a
/// passphrase is given.
pub fn home_with_key(key: &PrivateKey, passphrase: Option<&str>) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let ssh = home.path().join(".ssh");
    fs::create_dir(&ssh).unwrap();
    let key = match passphrase {
        Some(p) => key.encrypt(&mut rand::rng(), p).unwrap(),
        None => key.clone(),
    };
    let text = key
        .to_openssh(russh::keys::ssh_key::LineEnding::LF)
        .unwrap();
    fs::write(ssh.join("id_ed25519"), text.as_bytes()).unwrap();
    home
}

pub fn exists(path: &Path) -> bool {
    path.exists()
}

/// The folder a `find '<dir>' -mindepth 1 -maxdepth 1 -printf ...` command names, its
/// shell quoting undone; None for any other command.
fn find_dir(command: &str) -> Option<String> {
    let rest = command.strip_prefix("find '")?;
    let mut dir = String::new();
    let mut chars = rest.chars().peekable();
    loop {
        match chars.next()? {
            // `'\''` is a quote inside the quoted folder.
            '\'' if chars.peek() == Some(&'\\') => {
                chars.next();
                chars.next();
                chars.next();
                dir.push('\'');
            }
            '\'' => break,
            c => dir.push(c),
        }
    }
    let tail: String = chars.collect();
    tail.starts_with(" -mindepth 1 -maxdepth 1 -printf ")
        .then_some(dir)
}

/// One -printf record: type, the type a link leads to, size, modified seconds, path.
fn record(kind: char, target: char, meta: &fs::Metadata, path: &str) -> Vec<u8> {
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64());
    let mut out = format!("{kind}\t{target}\t{}\t{modified:.10}\t{path}", meta.len()).into_bytes();
    out.push(0);
    out
}

/// What `find -H <dir> -mindepth 0 -maxdepth 1 -printf '%y\t%Y\t%s\t%T@\t%P\0'` writes:
/// the folder itself first (an empty %P; followed when it is a link, as -H does), then
/// each entry as itself (a link as `l`, with what it leads to). `with_own` false leaves
/// the folder's own record out.
fn gnu_find_h(root: &Path, dir: &str, with_own: bool) -> Vec<u8> {
    let folder = root.join(dir.trim_start_matches('/'));
    let mut out = Vec::new();
    let Ok(own) = fs::metadata(&folder) else {
        return out;
    };
    if with_own {
        let kind = if own.is_dir() { 'd' } else { 'f' };
        out.extend(record(kind, kind, &own, ""));
    }
    if !own.is_dir() {
        return out;
    }
    for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(itself) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let leads_to = fs::metadata(entry.path()).ok();
        let type_of = |m: &fs::Metadata| if m.is_dir() { 'd' } else { 'f' };
        let (kind, target) = if itself.file_type().is_symlink() {
            ('l', leads_to.as_ref().map_or('N', type_of))
        } else {
            (type_of(&itself), type_of(&itself))
        };
        out.extend(record(kind, target, &itself, &name));
    }
    out
}

/// What GNU find's -printf '%y\t%s\t%T@\t%P\0' writes for one level of `dir` under `root`,
/// run without -H as 13A first ran it: a folder that is a link prints nothing.
fn gnu_find(root: &Path, dir: &str) -> Vec<u8> {
    let folder = root.join(dir.trim_start_matches('/'));
    if fs::symlink_metadata(&folder).is_ok_and(|m| m.file_type().is_symlink()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let kind = if meta.is_dir() { 'd' } else { 'f' };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0.0, |d| d.as_secs_f64());
        let name = entry.file_name().to_string_lossy().into_owned();
        out.extend_from_slice(
            format!("{kind}\t{kind}\t{}\t{modified:.10}\t{name}", meta.len()).as_bytes(),
        );
        out.push(0);
    }
    out
}
