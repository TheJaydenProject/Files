//! Task 13.7 (B-32): a host behind a jump host connects, each hop checked as its own
//! server; and Pageant, when it isn't running, is no failure.

mod support;

use files_net::{SftpClient, SshContext, connect, parse_ssh_config};
use support::{Script, ServerOptions, TestSecrets, TestServer};

#[tokio::test]
async fn a_proxy_jump_that_doesnt_read_refuses_and_names_it() {
    // 13A fix X15 (review A-M2): a ProxyJump Files can't read is no reason to connect
    // straight to the host, which the config said to reach through another; the
    // connection refuses, naming the value, before anything is sent.
    let server = TestServer::start(ServerOptions::default()).await;
    let mut ctx = SshContext::new(TestSecrets::new());
    ctx.config = parse_ssh_config(&format!(
        "Host inner\n  HostName 127.0.0.1\n  Port {}\n  ProxyJump bastion:notaport\n",
        server.port()
    ));
    ctx.host_keys
        .lock()
        .unwrap()
        .pin("127.0.0.1", server.port(), &server.host_key());
    let ask = Script::new(vec![support::password("secret-pw", false)]);
    let mut connection = server.connection("tester");
    connection.host = "inner".into();
    connection.port = None;
    let refused = connect(&connection, &ctx, ask.as_ref())
        .await
        .err()
        .unwrap();
    assert!(
        refused.message.contains("bastion:notaport"),
        "{}",
        refused.message
    );
    assert!(ask.asked().is_empty(), "no password was asked for or sent");
}

#[tokio::test]
async fn a_proxy_command_refuses_and_names_it() {
    // 13A second round, Y12: Files runs no ProxyCommand, and the config said not to reach
    // the host straight; the connection refuses, naming the directive and its value,
    // before anything is sent.
    let server = TestServer::start(ServerOptions::default()).await;
    let mut ctx = SshContext::new(TestSecrets::new());
    ctx.config = parse_ssh_config(&format!(
        "Host inner\n  HostName 127.0.0.1\n  Port {}\n  ProxyCommand ssh -W %h:%p bastion\n",
        server.port()
    ));
    ctx.host_keys
        .lock()
        .unwrap()
        .pin("127.0.0.1", server.port(), &server.host_key());
    let ask = Script::new(vec![support::password("secret-pw", false)]);
    let mut connection = server.connection("tester");
    connection.host = "inner".into();
    connection.port = None;
    let refused = connect(&connection, &ctx, ask.as_ref())
        .await
        .err()
        .expect("refused, not connected straight to the host");
    for part in ["ProxyCommand", "ssh -W %h:%p bastion"] {
        assert!(refused.message.contains(part), "{}", refused.message);
    }
    assert!(ask.asked().is_empty(), "no password was asked for or sent");
}

#[tokio::test]
async fn connects_through_a_jump_host() {
    let bastion = TestServer::start(ServerOptions::default()).await;
    let inner = TestServer::start(ServerOptions {
        password: Some("inner-pw".into()),
        ..ServerOptions::default()
    })
    .await;
    std::fs::write(inner.path("behind.txt"), "x").unwrap();
    let mut ctx = SshContext::new(TestSecrets::new());
    ctx.config = parse_ssh_config(&format!(
        "Host inner\n  HostName 127.0.0.1\n  Port {}\n  ProxyJump tester@127.0.0.1:{}\n",
        inner.port(),
        bastion.port()
    ));
    {
        let mut keys = ctx.host_keys.lock().unwrap();
        keys.pin("127.0.0.1", bastion.port(), &bastion.host_key());
        keys.pin("127.0.0.1", inner.port(), &inner.host_key());
    }
    // The bastion's password first, then the inner server's.
    let ask = Script::new(vec![
        support::password("secret-pw", false),
        support::password("inner-pw", false),
    ]);
    let mut connection = inner.connection("tester");
    connection.host = "inner".into();
    connection.port = None;
    let session = connect(&connection, &ctx, ask.as_ref()).await.unwrap();
    assert_eq!(session.port(), inner.port());
    // The bastion was asked to reach the inner server, and only that.
    assert_eq!(
        bastion.forwards(),
        [format!("127.0.0.1:{}", inner.port())],
        "one direct-tcpip channel, to the next hop"
    );
    let sftp = SftpClient::open(&session).await.unwrap();
    let mut names = Vec::new();
    sftp.list("/", &mut |batch| {
        names.extend(batch.iter().map(|e| String::from_utf16_lossy(&e.name)));
    })
    .await
    .unwrap();
    assert_eq!(names, ["behind.txt"]);
}

#[tokio::test]
async fn agents_are_asked_in_order_and_absent_ones_passed_over() {
    // B-32: after the Windows OpenSSH agent, Pageant when allowed; neither running here (no
    // agent pipe is named, and no Pageant window is open in a test), so each is passed
    // over and the password still signs in. Named for what it proves (13A fix X22): a
    // running Pageant's keys aren't faked here.
    use files_net::AgentSource;
    let server = TestServer::start(ServerOptions::default()).await;
    let mut ctx = SshContext::new(TestSecrets::new());
    ctx.agent = Some(r"\\.\pipe\files-test-no-such-agent".into());
    ctx.pageant = true;
    assert_eq!(
        files_net::agent_order(&ctx),
        [
            AgentSource::OpenSsh(r"\\.\pipe\files-test-no-such-agent".into()),
            AgentSource::Pageant,
        ]
    );
    ctx.host_keys
        .lock()
        .unwrap()
        .pin("127.0.0.1", server.port(), &server.host_key());
    let ask = Script::new(vec![support::password("secret-pw", false)]);
    connect(&server.connection("tester"), &ctx, ask.as_ref())
        .await
        .unwrap();
    // Off, Pageant isn't asked; with no agent named, none is.
    ctx.pageant = false;
    ctx.agent = None;
    assert!(files_net::agent_order(&ctx).is_empty());
}

#[tokio::test]
async fn each_hop_has_its_own_host_key_check() {
    let bastion = TestServer::start(ServerOptions::default()).await;
    let inner = TestServer::start(ServerOptions::default()).await;
    let mut ctx = SshContext::new(TestSecrets::new());
    ctx.config = parse_ssh_config(&format!(
        "Host inner\n  HostName 127.0.0.1\n  Port {}\n  ProxyJump tester@127.0.0.1:{}\n",
        inner.port(),
        bastion.port()
    ));
    // Only the inner server's key is known: the bastion's new key is asked about first,
    // and No stops there, before anything reaches the inner server.
    ctx.host_keys
        .lock()
        .unwrap()
        .pin("127.0.0.1", inner.port(), &inner.host_key());
    let ask = Script::new(vec![files_net::Answer::No]);
    let mut connection = inner.connection("tester");
    connection.host = "inner".into();
    connection.port = None;
    let Err(refused) = connect(&connection, &ctx, ask.as_ref()).await else {
        panic!("connected though the bastion's key was refused");
    };
    assert_eq!(refused.code, files_core::ErrorCode::Cancelled);
    assert!(matches!(
        ask.asked().first(),
        Some(files_net::Question::HostKey { port, .. }) if *port == bastion.port()
    ));
    assert!(bastion.forwards().is_empty());
}
