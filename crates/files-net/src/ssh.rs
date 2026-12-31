//! SSH connections (DESIGN D-23, 10, 11): the server's key checked against known_hosts and
//! the pinned keys, then sign-in through the Windows OpenSSH agent, key files (asking for
//! a passphrase when one is encrypted), then a password or the server's own prompts
//! (Credential Manager first, then asking, with Save offered).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use files_core::{ErrorCode, IpcError};
use russh::MethodKind;
use russh::client::{self, AuthResult, KeyboardInteractiveAuthResponse};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate};

use crate::credentials::{APP_ID, secret_target_in};
use crate::{Answer, Connection, HostKeyCheck, HostKeys, Question, Questions, Secret, SshConfig};

/// How long connecting may take, up to the server's key (DESIGN 10).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a request may go unanswered once connected (DESIGN 10).
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// Where passwords are kept and found.
pub trait SecretStore: Send + Sync {
    fn load(&self, connection: &Connection) -> Result<Option<Secret>, IpcError>;
    fn save(&self, connection: &Connection, secret: &Secret) -> Result<(), IpcError>;
}

/// Windows Credential Manager, under the app id (tests use a prefix of their own).
#[derive(Debug, Clone)]
pub struct CredentialStore {
    prefix: String,
}

impl Default for CredentialStore {
    fn default() -> Self {
        CredentialStore::with_prefix(APP_ID)
    }
}

impl CredentialStore {
    pub fn with_prefix(prefix: impl Into<String>) -> CredentialStore {
        CredentialStore {
            prefix: prefix.into(),
        }
    }

    /// The target `connection`'s password is kept under.
    pub fn target(&self, connection: &Connection) -> String {
        secret_target_in(&self.prefix, connection)
    }
}

impl SecretStore for CredentialStore {
    fn load(&self, connection: &Connection) -> Result<Option<Secret>, IpcError> {
        crate::load_secret(&self.target(connection))
    }

    fn save(&self, connection: &Connection, secret: &Secret) -> Result<(), IpcError> {
        crate::save_secret(&self.target(connection), secret)
    }
}

/// Keeps the `[ssh_keys]` table in state.toml after a key is pinned.
/// Keeps one pinned `[ssh_keys]` entry (name, value) in state.toml; only that entry is
/// written, so a hand edit of the others while Files runs stays.
pub type KeepPins = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// What connecting reads and writes besides the connection itself.
pub struct SshContext {
    /// `~/.ssh/config`, parsed.
    pub config: SshConfig,
    /// The folder `~` stands for; the default key files are in its `.ssh`.
    pub home: Option<PathBuf>,
    pub host_keys: Arc<Mutex<HostKeys>>,
    /// Called with `[ssh_keys]` after a key is pinned, to keep it in state.toml.
    pub on_pin: Option<KeepPins>,
    pub secrets: Arc<dyn SecretStore>,
    /// The agent's named pipe (`\\.\pipe\openssh-ssh-agent`); None asks no agent.
    pub agent: Option<String>,
    /// Pageant (PuTTY's agent) is asked after the OpenSSH agent, when it runs (B-32).
    pub pageant: bool,
    pub connect_timeout: Duration,
}

impl SshContext {
    /// No config, no home, no agent, nothing pinned: what a test starts from.
    pub fn new(secrets: Arc<dyn SecretStore>) -> SshContext {
        SshContext {
            config: SshConfig::default(),
            home: None,
            host_keys: Arc::new(Mutex::new(HostKeys::default())),
            on_pin: None,
            secrets,
            agent: None,
            pageant: false,
            connect_timeout: CONNECT_TIMEOUT,
        }
    }
}

/// A signed-in connection to one server.
pub struct SshSession {
    pub(crate) handle: client::Handle<Client>,
    host: String,
    port: u16,
    user: String,
    notes: Vec<String>,
    /// The jump hosts crossed on the way (ProxyJump, B-32), first to last: their
    /// connections carry this one, so they live as long as it does.
    jumps: Vec<SshSession>,
}

impl SshSession {
    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    /// Things to tell the person that didn't stop the connection ("The password wasn't
    /// saved: …").
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// The connection is gone (the server closed it, or the network dropped).
    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }
}

/// Where and as whom to connect, after `~/.ssh/config` filled in what the connection
/// leaves out.
struct Target {
    host: String,
    port: u16,
    user: String,
    identity_files: Vec<PathBuf>,
    identities_only: bool,
    /// ProxyJump's hosts to cross first (B-32).
    jumps: Vec<crate::JumpHop>,
    /// A ProxyJump that doesn't read, as written (13A fix X15).
    jump_unread: Option<String>,
    /// A ProxyCommand, as written: Files runs none (13A second round, Y12).
    proxy_command: Option<String>,
}

/// The user an SSH connection signs in as: its own, else the one `~/.ssh/config` gives,
/// else (as OpenSSH does) the name you signed in to Windows with.
pub fn resolved_user(connection: &Connection, config: &SshConfig) -> String {
    let settings = config.resolve(connection.host.trim());
    [Some(connection.user.trim().to_owned()), settings.user]
        .into_iter()
        .flatten()
        .find(|u| !u.is_empty())
        .unwrap_or_else(|| std::env::var("USERNAME").unwrap_or_default())
}

impl Target {
    fn of(connection: &Connection, ctx: &SshContext) -> Target {
        let settings = ctx.config.resolve(connection.host.trim());
        let host = settings
            .host_name
            .clone()
            .unwrap_or_else(|| connection.host.trim().to_owned());
        let port = connection.port.or(settings.port).unwrap_or(22);
        let user = resolved_user(connection, &ctx.config);
        let written: Vec<String> = if settings.identity_files.is_empty() {
            ["id_ed25519", "id_ecdsa", "id_rsa"]
                .iter()
                .map(|name| format!("~/.ssh/{name}"))
                .collect()
        } else {
            settings.identity_files.clone()
        };
        let identity_files = written
            .iter()
            .filter_map(|file| expand(file, ctx.home.as_deref(), &host, &user))
            .collect();
        Target {
            host,
            port,
            user,
            identity_files,
            identities_only: settings.identities_only,
            jumps: settings.proxy_jump.clone(),
            jump_unread: settings.proxy_jump_unread.clone(),
            proxy_command: settings.proxy_command.clone(),
        }
    }

    /// Refuses a ProxyJump that doesn't read, or a ProxyCommand (Y12), naming it, before
    /// anything is sent: the config said to reach the host through something else, so it
    /// isn't reached straight.
    fn refuse_unread_proxy(&self, name: &str) -> Result<(), IpcError> {
        let refused = |why: String| Err(IpcError::new(ErrorCode::Invalid, why));
        if let Some(value) = &self.proxy_command {
            return refused(format!(
                "~/.ssh/config gives {name} a ProxyCommand, “{value}”, and Files doesn't run one, so Files didn't connect."
            ));
        }
        match &self.jump_unread {
            Some(value) => refused(format!(
                "The ProxyJump that ~/.ssh/config gives {name}, “{value}”, isn't one Files can read, so Files didn't connect."
            )),
            None => Ok(()),
        }
    }

    /// A jump host as a server of its own: its name resolved through `~/.ssh/config` as
    /// any host's is (HostName, User, Port, IdentityFile), with no jumps of its own.
    fn of_hop(hop: &crate::JumpHop, ctx: &SshContext) -> (Target, Connection) {
        let connection = Connection {
            id: format!("jump:{}", hop.host),
            kind: crate::ConnKind::Ssh,
            name: hop.host.clone(),
            host: hop.host.clone(),
            user: hop.user.clone().unwrap_or_default(),
            port: hop.port,
            path: None,
            options: std::collections::BTreeMap::new(),
        };
        let mut target = Target::of(&connection, ctx);
        target.jumps.clear();
        (target, connection)
    }

    /// `host` or `host:port`, as messages name the server.
    fn label(&self) -> String {
        if self.port == 22 {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

/// A config file path with `~`, `%d`, `%h`, `%r`, `%u` and `%%` expanded; None when it
/// needs a home there is none of.
fn expand(file: &str, home: Option<&std::path::Path>, host: &str, user: &str) -> Option<PathBuf> {
    let home_text = home.map(|h| h.display().to_string());
    let mut text = String::new();
    let mut chars = file.chars().peekable();
    if file.starts_with('~') {
        text.push_str(home_text.as_deref()?);
        chars.next();
    }
    while let Some(c) = chars.next() {
        if c != '%' {
            text.push(c);
            continue;
        }
        match chars.next() {
            Some('d') => text.push_str(home_text.as_deref()?),
            Some('h') => text.push_str(host),
            Some('r' | 'u') => text.push_str(user),
            Some('%') => text.push('%'),
            Some(other) => {
                text.push('%');
                text.push(other);
            }
            None => text.push('%'),
        }
    }
    Some(PathBuf::from(text))
}

/// The SSH client's side of the handshake: the server's key is checked against the keys
/// Files trusts, and only a known one goes on. What was seen is kept for `connect`.
pub(crate) struct Client {
    host: String,
    port: u16,
    host_keys: Arc<Mutex<HostKeys>>,
    seen: Arc<Mutex<Option<(PublicKey, HostKeyCheck)>>>,
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        presented: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let key = match presented {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            // A host certificate is judged by the key it certifies: no certificate
            // authority is trusted on its own.
            PublicKeyOrCertificate::Certificate(cert) => {
                PublicKey::new(cert.public_key().clone(), "")
            }
        };
        let check = lock(&self.host_keys).check(&self.host, self.port, &key);
        let is_known = check == HostKeyCheck::Known;
        *lock(&self.seen) = Some((key, check));
        Ok(is_known)
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// How a handshake ended short of a connection.
enum Refused {
    /// A key never seen: the person decides.
    NewKey(Box<PublicKey>, crate::Fingerprint),
    /// Another key than the one recorded: blocked.
    Changed(crate::Fingerprint, crate::Fingerprint),
    /// A key known_hosts marks revoked: blocked, with no old key to forget.
    Revoked(crate::Fingerprint),
    Failed(IpcError),
}

fn client_config(recorded: &[russh::keys::Algorithm]) -> client::Config {
    let mut config = client::Config::default();
    config.nodelay = true;
    // Asked every 15 s while idle; three missed answers end the connection.
    config.keepalive_interval = Some(Duration::from_secs(15));
    config.keepalive_max = 3;
    // The types of key Files has recorded for the server go first, so a server holding
    // several keys shows the one Files can check.
    let family = |a: &russh::keys::Algorithm| match a {
        russh::keys::Algorithm::Rsa { .. } => "rsa".to_owned(),
        other => other.as_str().to_owned(),
    };
    let wanted: Vec<String> = recorded.iter().map(family).collect();
    let mut keys = config.preferred.key.to_vec();
    keys.sort_by_key(|a| !wanted.contains(&family(a)));
    config.preferred.key = std::borrow::Cow::Owned(keys);
    config
}

/// Connects and exchanges keys within the connect timeout, stopping at a key that isn't
/// known; the person is asked about a new key afterwards, never while the clock runs.
/// `via` is the jump host the connection goes through (a direct-tcpip channel), or None
/// for a TCP connection of its own.
async fn handshake(
    target: &Target,
    ctx: &SshContext,
    via: Option<&client::Handle<Client>>,
) -> Result<client::Handle<Client>, Refused> {
    let seen = Arc::new(Mutex::new(None));
    let handler = Client {
        host: target.host.clone(),
        port: target.port,
        host_keys: ctx.host_keys.clone(),
        seen: seen.clone(),
    };
    let recorded = lock(&ctx.host_keys).recorded_algorithms(&target.host, target.port);
    let attempt = async {
        let config = Arc::new(client_config(&recorded));
        match via {
            Some(jump) => {
                let channel = jump
                    .channel_open_direct_tcpip(
                        target.host.as_str(),
                        u32::from(target.port),
                        "127.0.0.1",
                        0,
                    )
                    .await
                    .map_err(|e| through_jump_refused(target, &e))?;
                client::connect_stream(config, channel.into_stream(), handler)
                    .await
                    .map_err(|e| lost(target, &e))
            }
            None => {
                let stream = tokio::net::TcpStream::connect((target.host.as_str(), target.port))
                    .await
                    .map_err(|e| unreachable(target, &e))?;
                client::connect_stream(config, stream, handler)
                    .await
                    .map_err(|e| lost(target, &e))
            }
        }
    };
    let result = match tokio::time::timeout(ctx.connect_timeout, attempt).await {
        Ok(result) => result,
        Err(_) => {
            return Err(Refused::Failed(
                IpcError::new(
                    ErrorCode::RemoteDown,
                    format!(
                        "{} didn't answer within {} seconds.",
                        target.label(),
                        ctx.connect_timeout.as_secs()
                    ),
                )
                .retryable(),
            ));
        }
    };
    result.map_err(|failed| match lock(&seen).take() {
        Some((key, HostKeyCheck::New(print))) => Refused::NewKey(Box::new(key), print),
        Some((_, HostKeyCheck::Changed { old, new })) => Refused::Changed(old, new),
        Some((_, HostKeyCheck::Revoked(key))) => Refused::Revoked(key),
        _ => Refused::Failed(failed),
    })
}

fn unreachable(target: &Target, e: &std::io::Error) -> IpcError {
    let message = match e.kind() {
        std::io::ErrorKind::ConnectionRefused => {
            format!("{} refused the connection.", target.label())
        }
        std::io::ErrorKind::TimedOut => format!("{} didn't answer.", target.label()),
        // Windows' "No such host is known" (WSAHOST_NOT_FOUND).
        _ if e.raw_os_error() == Some(11001) => format!("Files couldn't find {}.", target.host),
        _ => format!("Files couldn't reach {}.", target.label()),
    };
    IpcError::new(ErrorCode::RemoteDown, message)
        .with_detail(e.to_string())
        .retryable()
}

/// The jump host wouldn't open a way to the next server (its own rules, or the next
/// server isn't reachable from it).
fn through_jump_refused(target: &Target, e: &russh::Error) -> IpcError {
    IpcError::new(
        ErrorCode::RemoteDown,
        format!("The jump host couldn't reach {}.", target.label()),
    )
    .with_detail(e.to_string())
    .retryable()
}

fn lost(target: &Target, e: &russh::Error) -> IpcError {
    IpcError::new(
        ErrorCode::RemoteDown,
        format!("The connection to {} was lost.", target.label()),
    )
    .with_detail(e.to_string())
    .retryable()
}

fn changed(target: &Target, old: &crate::Fingerprint, new: &crate::Fingerprint) -> IpcError {
    IpcError::new(
        ErrorCode::AccessDenied,
        format!(
            "The host key of {} changed, so Files didn't connect.",
            target.label()
        ),
    )
    // Two lines the window reads to show both keys beside Forget the old key.
    .with_detail(format!("Old key: {old}\nNew key: {new}"))
}

/// Forgetting can't help here: the mark is in a known_hosts file Files only reads.
fn revoked(label: &str, key: &crate::Fingerprint) -> IpcError {
    IpcError::new(
        ErrorCode::AccessDenied,
        format!(
            "The host key of {label} is marked revoked in known_hosts, so Files didn't connect."
        ),
    )
    .with_detail(format!("Revoked key: {key}"))
}

fn cancelled(target: &Target) -> IpcError {
    IpcError::new(
        ErrorCode::Cancelled,
        format!("Files didn't connect to {}.", target.label()),
    )
}

/// Connects to `connection`'s server and signs in, asking `ask` what it must: a new
/// host key first, then passphrases, passwords or the server's prompts. A changed key
/// blocks without asking.
pub async fn connect(
    connection: &Connection,
    ctx: &SshContext,
    ask: &dyn Questions,
) -> Result<SshSession, IpcError> {
    let target = Target::of(connection, ctx);
    target.refuse_unread_proxy(connection.host.trim())?;
    // ProxyJump (B-32): each hop is a server of its own, its key checked and its sign-in
    // asked, and each next one is reached through the one before. A hop's own ProxyJump
    // isn't followed (one level, ruling R4), but one that doesn't read refuses too, as
    // does a hop's ProxyCommand.
    let mut jumps: Vec<SshSession> = Vec::new();
    for hop in &target.jumps {
        let (hop_target, hop_connection) = Target::of_hop(hop, ctx);
        hop_target.refuse_unread_proxy(&hop.host)?;
        let via = jumps.last().map(|s| &s.handle);
        let session = connect_one(&hop_target, &hop_connection, ctx, ask, via).await?;
        jumps.push(session);
    }
    let via = jumps.last().map(|s| &s.handle);
    let mut session = connect_one(&target, connection, ctx, ask, via).await?;
    session.jumps = jumps;
    Ok(session)
}

/// One server's handshake and sign-in, over its own TCP connection or through `via`.
async fn connect_one(
    target: &Target,
    connection: &Connection,
    ctx: &SshContext,
    ask: &dyn Questions,
    via: Option<&client::Handle<Client>>,
) -> Result<SshSession, IpcError> {
    let handle = match handshake(target, ctx, via).await {
        Ok(handle) => handle,
        Err(Refused::NewKey(key, print)) => {
            let question = Question::HostKey {
                host: target.host.clone(),
                port: target.port,
                key_type: key.algorithm().to_string(),
                fingerprint: print.0,
            };
            if ask.ask(question).await != Answer::Yes {
                return Err(cancelled(target));
            }
            let (name, value) = lock(&ctx.host_keys).pin(&target.host, target.port, &key);
            if let Some(keep) = &ctx.on_pin {
                keep(&name, &value);
            }
            // Again with the key now known; any other key this time is refused.
            match handshake(target, ctx, via).await {
                Ok(handle) => handle,
                Err(Refused::NewKey(_, print)) => {
                    return Err(changed(target, &crate::fingerprint(&key), &print));
                }
                Err(Refused::Changed(old, new)) => return Err(changed(target, &old, &new)),
                Err(Refused::Revoked(key)) => return Err(revoked(&target.label(), &key)),
                Err(Refused::Failed(e)) => return Err(e),
            }
        }
        Err(Refused::Changed(old, new)) => return Err(changed(target, &old, &new)),
        Err(Refused::Revoked(key)) => return Err(revoked(&target.label(), &key)),
        Err(Refused::Failed(e)) => return Err(e),
    };
    // The password is kept under the connection's own name for the server, with the user
    // the config may have supplied.
    let for_secret = Connection {
        user: target.user.clone(),
        ..connection.clone()
    };
    let mut session = SshSession {
        handle,
        host: target.host.clone(),
        port: target.port,
        user: target.user.clone(),
        notes: Vec::new(),
        jumps: Vec::new(),
    };
    if sign_in(&mut session, target, &for_secret, ctx, ask).await? {
        Ok(session)
    } else {
        Err(IpcError::new(
            ErrorCode::AccessDenied,
            format!("{} didn't let {} sign in.", target.label(), target.user),
        ))
    }
}

/// Tries each way in, in order; false when none worked.
async fn sign_in(
    session: &mut SshSession,
    target: &Target,
    for_secret: &Connection,
    ctx: &SshContext,
    ask: &dyn Questions,
) -> Result<bool, IpcError> {
    let user = target.user.clone();
    // The "none" probe tells which methods the server takes.
    let offered = match session
        .handle
        .authenticate_none(&user)
        .await
        .map_err(|e| lost(target, &e))?
    {
        AuthResult::Success => return Ok(true),
        AuthResult::Failure {
            remaining_methods, ..
        } => remaining_methods,
    };
    let offers = |method: MethodKind| offered.contains(&method);
    if offers(MethodKind::PublicKey) {
        if !target.identities_only && by_agents(session, target, ctx).await? {
            return Ok(true);
        }
        for file in &target.identity_files {
            if by_key_file(session, target, file, ask).await? {
                return Ok(true);
            }
        }
    }
    if offers(MethodKind::Password) && by_password(session, target, for_secret, ctx, ask).await? {
        return Ok(true);
    }
    if offers(MethodKind::KeyboardInteractive) && by_prompts(session, target, ask).await? {
        return Ok(true);
    }
    Ok(false)
}

/// An SSH agent sign-in asks, in `agent_order`'s order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentSource {
    /// The Windows OpenSSH agent, at this named pipe.
    OpenSsh(String),
    /// PuTTY's Pageant (B-32).
    Pageant,
}

/// The agents a sign-in asks, in order: the Windows OpenSSH agent, then Pageant.
pub fn agent_order(ctx: &SshContext) -> Vec<AgentSource> {
    let mut order: Vec<AgentSource> = ctx
        .agent
        .iter()
        .cloned()
        .map(AgentSource::OpenSsh)
        .collect();
    if ctx.pageant {
        order.push(AgentSource::Pageant);
    }
    order
}

/// An agent of either kind, so the keys of all of them can be offered in one order.
type AnyAgent = russh::keys::agent::client::AgentClient<
    Box<dyn russh::keys::agent::client::AgentStream + Send + Unpin + 'static>,
>;

/// Signs in with the agents' keys. Every running agent is asked for its keys first, so
/// those the host's IdentityFile names go before any other whichever agent holds them
/// (13A second round, Y10); an agent that isn't running is no failure.
async fn by_agents(
    session: &mut SshSession,
    target: &Target,
    ctx: &SshContext,
) -> Result<bool, IpcError> {
    use russh::keys::agent::client::AgentClient;
    let mut agents: Vec<AnyAgent> = Vec::new();
    let mut held = Vec::new();
    for source in agent_order(ctx) {
        let connected = match source {
            AgentSource::OpenSsh(pipe) => AgentClient::connect_named_pipe(&pipe)
                .await
                .map(AgentClient::dynamic),
            AgentSource::Pageant => AgentClient::connect_pageant()
                .await
                .map(AgentClient::dynamic),
        };
        let Ok(mut agent) = connected else {
            continue;
        };
        let Ok(identities) = agent.request_identities().await else {
            continue;
        };
        held.push(
            identities
                .iter()
                .map(|identity| identity.public_key().into_owned())
                .collect(),
        );
        agents.push(agent);
    }
    for (key, at) in offer_order(held, &listed_keys(target)) {
        let hash = rsa_hash(session, &key).await;
        match session
            .handle
            .authenticate_publickey_with(&target.user, key, hash, &mut agents[at])
            .await
        {
            Ok(result) if result.success() => return Ok(true),
            Ok(_) => {}
            // A key the agent wouldn't sign with: try the next.
            Err(_) => {}
        }
    }
    Ok(false)
}

/// The keys each agent holds (in `agent_order`'s order), in the order they are offered,
/// each with the agent that signs for it: those the host's IdentityFile names first (13A
/// fix X11), so the right key goes before the server's limit on tries; the rest in the
/// agents' order. Keys match by their data, not their comments.
fn offer_order(held: Vec<Vec<PublicKey>>, listed: &[PublicKey]) -> Vec<(PublicKey, usize)> {
    let mut keys: Vec<(PublicKey, usize)> = held
        .into_iter()
        .enumerate()
        .flat_map(|(at, keys)| keys.into_iter().map(move |key| (key, at)))
        .collect();
    // A stable sort across every agent: false (listed) before true.
    keys.sort_by_key(|(key, _)| !listed.iter().any(|l| l.key_data() == key.key_data()));
    keys
}

/// The public halves of the host's IdentityFile keys, from the `.pub` file beside each;
/// a key without one is just not put first.
fn listed_keys(target: &Target) -> Vec<PublicKey> {
    target
        .identity_files
        .iter()
        .filter_map(|file| {
            let mut public = file.clone().into_os_string();
            public.push(".pub");
            russh::keys::load_public_key(PathBuf::from(public)).ok()
        })
        .collect()
}

/// The hash an RSA key signs with on this server; None for other keys.
async fn rsa_hash(session: &SshSession, key: &PublicKey) -> Option<HashAlg> {
    if key.algorithm().is_rsa() {
        session
            .handle
            .best_supported_rsa_hash()
            .await
            .ok()
            .flatten()
            .flatten()
    } else {
        None
    }
}

/// One key file: read (asking for its passphrase when it is encrypted, up to three
/// times) and offered. A missing or unreadable file, or one the person won't unlock, is
/// skipped.
async fn by_key_file(
    session: &mut SshSession,
    target: &Target,
    file: &std::path::Path,
    ask: &dyn Questions,
) -> Result<bool, IpcError> {
    if !file.is_file() {
        return Ok(false);
    }
    let key = match russh::keys::load_secret_key(file, None) {
        Ok(key) => key,
        Err(russh::keys::Error::KeyIsEncrypted) => {
            let mut wrong = false;
            let mut unlocked = None;
            for _ in 0..3 {
                let question = Question::Passphrase {
                    key_file: file.display().to_string(),
                    wrong,
                };
                let Answer::Text { text, .. } = ask.ask(question).await else {
                    return Ok(false);
                };
                match russh::keys::load_secret_key(file, Some(text.expose())) {
                    Ok(key) => {
                        unlocked = Some(key);
                        break;
                    }
                    Err(_) => wrong = true,
                }
            }
            match unlocked {
                Some(key) => key,
                None => return Ok(false),
            }
        }
        Err(_) => return Ok(false),
    };
    let hash = rsa_hash(session, key.public_key()).await;
    let result = session
        .handle
        .authenticate_publickey(
            &target.user,
            PrivateKeyWithHashAlg::new(Arc::new(key), hash),
        )
        .await
        .map_err(|e| lost(target, &e))?;
    Ok(result.success())
}

/// The password Credential Manager keeps, then asking (up to three times, saying when
/// the last one was refused); a typed password is kept only when the person asked and
/// the server took it.
async fn by_password(
    session: &mut SshSession,
    target: &Target,
    for_secret: &Connection,
    ctx: &SshContext,
    ask: &dyn Questions,
) -> Result<bool, IpcError> {
    let mut wrong = false;
    if let Some(saved) = ctx.secrets.load(for_secret)? {
        let result = session
            .handle
            .authenticate_password(&target.user, saved.expose())
            .await
            .map_err(|e| lost(target, &e))?;
        if result.success() {
            return Ok(true);
        }
        wrong = true;
    }
    for _ in 0..3 {
        let question = Question::Password {
            user: target.user.clone(),
            host: target.label(),
            wrong,
        };
        let Answer::Text { text, save } = ask.ask(question).await else {
            return Err(cancelled(target));
        };
        let result = session
            .handle
            .authenticate_password(&target.user, text.expose())
            .await
            .map_err(|e| lost(target, &e))?;
        if result.success() {
            if save && let Err(e) = ctx.secrets.save(for_secret, &text) {
                session
                    .notes
                    .push(format!("The password wasn't saved: {}", e.message));
            }
            return Ok(true);
        }
        wrong = true;
    }
    Ok(false)
}

/// The server's own prompts (keyboard-interactive), each round asked as one question.
async fn by_prompts(
    session: &mut SshSession,
    target: &Target,
    ask: &dyn Questions,
) -> Result<bool, IpcError> {
    let mut reply = session
        .handle
        .authenticate_keyboard_interactive_start(&target.user, None)
        .await
        .map_err(|e| lost(target, &e))?;
    // A server asks a few rounds at most; this many is a server that never stops.
    for _ in 0..8 {
        match reply {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
            KeyboardInteractiveAuthResponse::InfoRequest {
                name,
                instructions,
                prompts,
            } => {
                let answers = if prompts.is_empty() {
                    Vec::new()
                } else {
                    let question = Question::Prompts {
                        host: target.label(),
                        name,
                        instructions,
                        prompts: prompts
                            .into_iter()
                            .map(|p| crate::Prompt {
                                text: p.prompt,
                                echo: p.echo,
                            })
                            .collect(),
                    };
                    match ask.ask(question).await {
                        Answer::Texts(texts) => {
                            texts.iter().map(|t| t.expose().to_owned()).collect()
                        }
                        Answer::Text { text, .. } => vec![text.expose().to_owned()],
                        _ => return Err(cancelled(target)),
                    }
                };
                reply = session
                    .handle
                    .authenticate_keyboard_interactive_respond(answers)
                    .await
                    .map_err(|e| lost(target, &e))?;
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_revoked_key_is_refused_in_its_own_words_without_keys_to_forget() {
        let key = crate::Fingerprint("ssh-ed25519 SHA256:abc".to_owned());
        let refused = revoked("box.lan", &key);
        assert_eq!(refused.code, ErrorCode::AccessDenied);
        assert_eq!(
            refused.message,
            "The host key of box.lan is marked revoked in known_hosts, so Files didn't connect."
        );
        // No "Old key:" and "New key:" lines: the window offers no Forget the old key.
        assert_eq!(
            refused.detail.as_deref(),
            Some("Revoked key: ssh-ed25519 SHA256:abc")
        );
    }

    fn a_key(comment: &str) -> PublicKey {
        let private =
            russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
                .unwrap();
        let mut key = private.public_key().clone();
        key.set_comment(comment);
        key
    }

    #[test]
    fn agent_keys_the_host_names_are_offered_first() {
        // 13A fix X11 (review A-I3): the key IdentityFile names goes before the others an
        // agent holds, so it is offered before the server's limit on tries; the rest keep
        // the agent's order. A .pub file's comment needn't match the agent's.
        let (work, home, named) = (a_key("work"), a_key("home"), a_key("in the agent"));
        let mut listed = named.clone();
        listed.set_comment("in the .pub file");
        let keys = |offered: Vec<(PublicKey, usize)>| -> Vec<PublicKey> {
            offered.into_iter().map(|(key, _)| key).collect()
        };
        let one_agent = vec![vec![work.clone(), home.clone(), named.clone()]];
        let offered = offer_order(one_agent, std::slice::from_ref(&listed));
        assert_eq!(keys(offered), [named.clone(), work.clone(), home.clone()]);
        // Nothing named, or none of the agent's: the agent's order.
        assert_eq!(
            keys(offer_order(vec![vec![work.clone(), home.clone()]], &[])),
            [work.clone(), home.clone()]
        );
        assert_eq!(
            keys(offer_order(
                vec![vec![work.clone(), home.clone()]],
                &[a_key("elsewhere")]
            )),
            [work.clone(), home.clone()]
        );
        // 13A second round, Y10: across agents too. Pageant holds the named key, the
        // OpenSSH agent the others: it goes first, and is signed for by Pageant.
        let two_agents = vec![vec![work.clone(), home.clone()], vec![named.clone()]];
        assert_eq!(
            offer_order(two_agents, &[listed]),
            [(named, 1), (work, 0), (home, 0)]
        );
    }
}
