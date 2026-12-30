//! Task 7.2: connecting over SSH, the server's key, and signing in (DESIGN 10, 11).

mod support;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use files_core::ErrorCode;
use files_net::{Answer, HostKeys, Question, SecretStore, SshContext, connect, fingerprint};
use support::{
    Script, ServerOptions, TestSecrets, TestServer, home_with_key, key_from_seed, password,
};

/// Each `[ssh_keys]` table the context asked to keep.
type Saves = Arc<Mutex<Vec<BTreeMap<String, String>>>>;

/// A context whose pins are counted, with nothing known yet.
fn context(secrets: Arc<TestSecrets>) -> (SshContext, Saves) {
    let saves = Arc::new(Mutex::new(Vec::new()));
    let mut ctx = SshContext::new(secrets);
    let seen = saves.clone();
    ctx.on_pin = Some(Arc::new(move |name: &str, value: &str| {
        seen.lock()
            .unwrap()
            .push(BTreeMap::from([(name.to_owned(), value.to_owned())]));
    }));
    (ctx, saves)
}

/// A context that already trusts `server`'s key.
fn trusting(server: &TestServer, secrets: Arc<TestSecrets>) -> SshContext {
    let ctx = SshContext::new(secrets);
    ctx.host_keys
        .lock()
        .unwrap()
        .pin("127.0.0.1", server.port(), &server.host_key());
    ctx
}

#[tokio::test]
async fn new_host_key_asks_and_pins_on_yes() {
    let server = TestServer::start(ServerOptions::default()).await;
    let secrets = TestSecrets::new();
    let (ctx, saves) = context(secrets.clone());
    let conn = server.connection("tester");
    let ask = Script::new(vec![Answer::Yes, password("secret-pw", false)]);
    let session = connect(&conn, &ctx, ask.as_ref()).await.unwrap();
    assert_eq!((session.host(), session.user()), ("127.0.0.1", "tester"));
    // First the key, with the fingerprint OpenSSH would print; then the password.
    let asked = ask.asked();
    assert_eq!(
        asked[0],
        Question::HostKey {
            host: "127.0.0.1".to_owned(),
            port: server.port(),
            key_type: "ssh-ed25519".to_owned(),
            fingerprint: fingerprint(&server.host_key()).0,
        }
    );
    assert!(matches!(asked[1], Question::Password { wrong: false, .. }));
    let name = format!("127.0.0.1:{}", server.port());
    assert!(ctx.host_keys.lock().unwrap().pinned().contains_key(&name));
    // Kept in state.toml through the callback, once.
    assert_eq!(saves.lock().unwrap().len(), 1);
    assert!(saves.lock().unwrap()[0].contains_key(&name));
    // Known now: connecting again asks nothing about the key.
    let again = Script::new(vec![password("secret-pw", false)]);
    connect(&conn, &ctx, again.as_ref()).await.unwrap();
    assert!(
        !again
            .asked()
            .iter()
            .any(|q| matches!(q, Question::HostKey { .. }))
    );
    // No pins nothing and doesn't connect.
    let (fresh, fresh_saves) = context(secrets.clone());
    let no = Script::new(vec![Answer::No]);
    let refused = connect(&conn, &fresh, no.as_ref()).await.err().unwrap();
    assert_eq!(refused.code, ErrorCode::Cancelled);
    assert!(fresh.host_keys.lock().unwrap().pinned().is_empty());
    assert!(fresh_saves.lock().unwrap().is_empty());
}

#[tokio::test]
async fn changed_host_key_blocks() {
    let server = TestServer::start(ServerOptions::default()).await;
    let secrets = TestSecrets::new();
    let (ctx, saves) = context(secrets.clone());
    let conn = server.connection("tester");
    let first = Script::new(vec![Answer::Yes, password("secret-pw", false)]);
    connect(&conn, &ctx, first.as_ref()).await.unwrap();
    let old = server.host_key();
    let name = format!("127.0.0.1:{}", server.port());
    let pinned_before = ctx.host_keys.lock().unwrap().pinned()[&name].clone();
    server.swap_host_key();
    // Even a script ready to say yes never gets asked: nothing proceeds.
    let ready = Script::new(vec![Answer::Yes, password("secret-pw", false)]);
    let blocked = connect(&conn, &ctx, ready.as_ref()).await.err().unwrap();
    assert_eq!(blocked.code, ErrorCode::AccessDenied);
    let detail = blocked.detail.clone().unwrap_or_default();
    assert!(detail.contains(&fingerprint(&old).0), "{detail}");
    assert!(
        detail.contains(&fingerprint(&server.host_key()).0),
        "{detail}"
    );
    assert!(blocked.message.contains("changed"), "{}", blocked.message);
    assert!(ready.asked().is_empty(), "{:?}", ready.asked());
    // Nothing was pinned over the old key.
    assert_eq!(ctx.host_keys.lock().unwrap().pinned()[&name], pinned_before);
    assert_eq!(saves.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_key_of_another_type_is_blocked_too() {
    let server = TestServer::start(ServerOptions::default()).await;
    let (ctx, saves) = context(TestSecrets::new());
    let conn = server.connection("tester");
    let first = Script::new(vec![Answer::Yes, password("secret-pw", false)]);
    connect(&conn, &ctx, first.as_ref()).await.unwrap();
    let old = server.host_key();
    // Someone in the middle offers only an ECDSA key: not a new server, a changed key.
    server.swap_host_key_to_ecdsa();
    let ready = Script::new(vec![Answer::Yes, password("secret-pw", false)]);
    let blocked = connect(&conn, &ctx, ready.as_ref()).await.err().unwrap();
    assert_eq!(blocked.code, ErrorCode::AccessDenied);
    let detail = blocked.detail.clone().unwrap_or_default();
    assert!(
        detail.starts_with(&format!("Old key: ssh-ed25519 {}", fingerprint(&old).0)),
        "{detail}"
    );
    assert!(
        detail.contains("\nNew key: ecdsa-sha2-nistp256 SHA256:"),
        "{detail}"
    );
    assert!(ready.asked().is_empty(), "{:?}", ready.asked());
    assert_eq!(saves.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn the_recorded_key_type_is_asked_for_first() {
    let server = TestServer::start(ServerOptions::default()).await;
    // The server offers an Ed25519 and an ECDSA key; Files has the ECDSA one pinned.
    let ecdsa = support::ecdsa_key();
    server.offer_also(ecdsa.clone());
    let ctx = SshContext::new(TestSecrets::new());
    ctx.host_keys
        .lock()
        .unwrap()
        .pin("127.0.0.1", server.port(), ecdsa.public_key());
    let silent_but_password = Script::new(vec![password("secret-pw", false)]);
    connect(
        &server.connection("tester"),
        &ctx,
        silent_but_password.as_ref(),
    )
    .await
    .unwrap();
    assert!(
        !silent_but_password
            .asked()
            .iter()
            .any(|q| matches!(q, Question::HostKey { .. })),
        "{:?}",
        silent_but_password.asked()
    );
}

#[tokio::test]
async fn forgetting_a_key_known_hosts_holds_lets_the_new_one_be_asked_about() {
    let server = TestServer::start(ServerOptions::default()).await;
    let home = tempfile::tempdir().unwrap();
    let known = home.path().join("known_hosts");
    std::fs::write(
        &known,
        format!(
            "[127.0.0.1]:{} {}\n",
            server.port(),
            server.host_key().to_openssh().unwrap()
        ),
    )
    .unwrap();
    let mut ctx = SshContext::new(TestSecrets::new());
    ctx.host_keys = Arc::new(Mutex::new(HostKeys::new(vec![known], BTreeMap::new())));
    let conn = server.connection("tester");
    connect(
        &conn,
        &ctx,
        Script::new(vec![password("secret-pw", false)]).as_ref(),
    )
    .await
    .unwrap();
    server.swap_host_key();
    let blocked = connect(&conn, &ctx, Script::new(Vec::new()).as_ref())
        .await
        .err()
        .unwrap();
    assert_eq!(blocked.code, ErrorCode::AccessDenied);
    // The deliberate step: forget, then the new key is asked about as for a new server.
    assert!(
        ctx.host_keys
            .lock()
            .unwrap()
            .forget("127.0.0.1", server.port())
    );
    let ask = Script::new(vec![Answer::Yes, password("secret-pw", false)]);
    connect(&conn, &ctx, ask.as_ref()).await.unwrap();
    assert!(
        matches!(ask.asked().first(), Some(Question::HostKey { .. })),
        "{:?}",
        ask.asked()
    );
}

#[tokio::test]
async fn password_auth_uses_saved_secret() {
    let server = TestServer::start(ServerOptions::default()).await;
    let secrets = TestSecrets::new();
    let ctx = trusting(&server, secrets.clone());
    let conn = server.connection("tester");
    secrets
        .save(&conn, &files_net::Secret::new("secret-pw"))
        .unwrap();
    let silent = Script::new(Vec::new());
    connect(&conn, &ctx, silent.as_ref()).await.unwrap();
    assert!(silent.asked().is_empty(), "{:?}", silent.asked());
}

#[tokio::test]
async fn a_typed_password_is_saved_only_when_asked_and_a_wrong_one_asks_again() {
    let server = TestServer::start(ServerOptions::default()).await;
    let secrets = TestSecrets::new();
    let ctx = trusting(&server, secrets.clone());
    let conn = server.connection("tester");
    let ask = Script::new(vec![password("nope", true), password("secret-pw", true)]);
    connect(&conn, &ctx, ask.as_ref()).await.unwrap();
    let asked = ask.asked();
    assert!(matches!(asked[0], Question::Password { wrong: false, .. }));
    assert!(matches!(asked[1], Question::Password { wrong: true, .. }));
    // The one that worked is kept, never the refused one.
    assert_eq!(
        secrets.load(&conn).unwrap().map(|s| s.expose().to_owned()),
        Some("secret-pw".to_owned())
    );
    // A saved password the server refuses asks, saying so.
    let other = TestServer::start(ServerOptions {
        password: Some("changed-pw".to_owned()),
        ..ServerOptions::default()
    })
    .await;
    let ctx = trusting(&other, secrets.clone());
    let conn = other.connection("tester");
    secrets
        .save(&conn, &files_net::Secret::new("old-pw"))
        .unwrap();
    let ask = Script::new(vec![password("changed-pw", false)]);
    connect(&conn, &ctx, ask.as_ref()).await.unwrap();
    assert!(matches!(
        ask.asked()[0],
        Question::Password { wrong: true, .. }
    ));
    // Cancel stops asking.
    let ask = Script::new(vec![Answer::Cancel]);
    let ctx = trusting(&other, TestSecrets::new());
    let cancelled = connect(&conn, &ctx, ask.as_ref()).await.err().unwrap();
    assert_eq!(cancelled.code, ErrorCode::Cancelled);
}

#[tokio::test]
async fn a_key_file_signs_in_and_an_encrypted_one_asks_for_its_passphrase() {
    let client = key_from_seed(7);
    let server = TestServer::start(ServerOptions {
        password: None,
        client_key: Some(client.public_key().clone()),
        ..ServerOptions::default()
    })
    .await;
    let conn = server.connection("tester");
    let home = home_with_key(&client, None);
    let mut ctx = trusting(&server, TestSecrets::new());
    ctx.home = Some(home.path().to_path_buf());
    let silent = Script::new(Vec::new());
    connect(&conn, &ctx, silent.as_ref()).await.unwrap();
    assert!(silent.asked().is_empty());
    // Encrypted: asked for, told when wrong.
    let locked = home_with_key(&client, Some("open sesame"));
    ctx.home = Some(locked.path().to_path_buf());
    let ask = Script::new(vec![
        password("wrong", false),
        password("open sesame", false),
    ]);
    connect(&conn, &ctx, ask.as_ref()).await.unwrap();
    let asked = ask.asked();
    assert!(
        matches!(&asked[0], Question::Passphrase { wrong: false, key_file } if key_file.ends_with("id_ed25519"))
    );
    assert!(matches!(asked[1], Question::Passphrase { wrong: true, .. }));
}

#[tokio::test]
async fn a_servers_own_prompts_are_asked() {
    let server = TestServer::start(ServerOptions {
        password: None,
        prompt_answer: Some("424242".to_owned()),
        ..ServerOptions::default()
    })
    .await;
    let ctx = trusting(&server, TestSecrets::new());
    let ask = Script::new(vec![Answer::Texts(vec![files_net::Secret::new("424242")])]);
    connect(&server.connection("tester"), &ctx, ask.as_ref())
        .await
        .unwrap();
    assert!(matches!(
        &ask.asked()[0],
        Question::Prompts { prompts, .. } if prompts.len() == 1 && !prompts[0].echo
    ));
}

#[tokio::test(start_paused = true)]
async fn connect_times_out_after_10_s() {
    // A listener that takes the connection and never says a word.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = silent.local_addr().unwrap().port();
    let held = tokio::spawn(async move {
        let mut kept = Vec::new();
        while let Ok((socket, _)) = silent.accept().await {
            kept.push(socket);
        }
    });
    let mut conn = support::TestServer::connection_to(port);
    conn.user = "tester".to_owned();
    let ctx = SshContext::new(TestSecrets::new());
    assert_eq!(ctx.connect_timeout, Duration::from_secs(10));
    let started = tokio::time::Instant::now();
    let failed = connect(&conn, &ctx, Script::new(Vec::new()).as_ref())
        .await
        .err()
        .unwrap();
    let waited = started.elapsed();
    assert_eq!(failed.code, ErrorCode::RemoteDown);
    assert!(failed.retryable);
    assert!(failed.message.contains("10 seconds"), "{}", failed.message);
    assert!(
        waited >= Duration::from_secs(10) && waited < Duration::from_secs(11),
        "{waited:?}"
    );
    held.abort();
}
