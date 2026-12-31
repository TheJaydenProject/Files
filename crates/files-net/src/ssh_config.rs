//! `~/.ssh/config` as OpenSSH reads it (DESIGN 10, Part II "Remote folders"): for each
//! setting the first value found wins, reading top to bottom through every `Host` block
//! whose patterns match (`*` and `?` wildcards, `!` to exclude); IdentityFile adds up.

/// The settings `~/.ssh/config` gives one host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostSettings {
    pub host_name: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    /// In the order written; `~` and `%` tokens as written (the caller expands them).
    pub identity_files: Vec<String>,
    pub identities_only: bool,
    /// `ProxyJump` (B-32): the hosts to cross first, in order; empty for none.
    pub proxy_jump: Vec<JumpHop>,
    /// A `ProxyJump` value that doesn't read, as written: the connection refuses and names
    /// it rather than going straight to the host (13A fix X15).
    pub proxy_jump_unread: Option<String>,
    /// `ProxyCommand`, as written, unless `none`: Files runs none, so the connection
    /// refuses and names it rather than going straight to the host (13A second round,
    /// Y12).
    pub proxy_command: Option<String>,
}

/// One host a connection crosses on its way (`[user@]host[:port]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JumpHop {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
}

/// A `ProxyJump` value: comma-separated hops, each `[user@]host[:port]`, an
/// `ssh://[user@]host[:port]` form, or a `[v6]:port` address; `none` is none. A value with
/// a hop that doesn't read is no jump at all.
pub fn parse_proxy_jump(value: &str) -> Vec<JumpHop> {
    let value = value.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    value
        .split(',')
        .map(|hop| jump_hop(hop.trim()))
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

/// One hop: `[user@]host[:port]`, `ssh://...` or `[user@][v6]:port`.
fn jump_hop(text: &str) -> Option<JumpHop> {
    let text = text.strip_prefix("ssh://").unwrap_or(text);
    let (user, place) = match text.rsplit_once('@') {
        Some((user, place)) if !user.is_empty() => (Some(user.to_owned()), place),
        Some(_) => return None,
        None => (None, text),
    };
    let (host, port) = if let Some(rest) = place.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(port) => Some(port.parse().ok()?),
            None if after.is_empty() => None,
            None => return None,
        };
        (host, port)
    } else {
        match place.rsplit_once(':') {
            Some((host, port)) => (host, Some(port.parse().ok()?)),
            None => (place, None),
        }
    };
    let is_plain = !host.is_empty() && !host.chars().any(|c| c.is_whitespace() || c == '/');
    is_plain.then(|| JumpHop {
        user,
        host: host.to_owned(),
        port,
    })
}

/// A parsed config file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SshConfig {
    blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Block {
    patterns: Vec<String>,
    settings: Vec<(String, String)>,
}

/// Reads `text`; lines it doesn't understand are skipped, as OpenSSH skips unknown keys it
/// is told to ignore. Settings before the first `Host` apply to every host; a `Match`
/// block is skipped whole.
pub fn parse_ssh_config(text: &str) -> SshConfig {
    let mut blocks = vec![Block {
        patterns: vec!["*".to_owned()],
        settings: Vec::new(),
    }];
    let mut in_match = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = split_key_value(line) else {
            continue;
        };
        match key.as_str() {
            "host" => {
                in_match = false;
                blocks.push(Block {
                    patterns: words(value),
                    settings: Vec::new(),
                });
            }
            "match" => in_match = true,
            _ if in_match => {}
            _ => {
                if let Some(block) = blocks.last_mut() {
                    block.settings.push((key, unquote(value).to_owned()));
                }
            }
        }
    }
    SshConfig { blocks }
}

impl SshConfig {
    /// What the config says for `alias`, the name the connection uses.
    pub fn resolve(&self, alias: &str) -> HostSettings {
        let mut out = HostSettings::default();
        let mut identities_only = None;
        // ProxyJump and ProxyCommand: whichever comes first wins, as in OpenSSH.
        let mut proxy: Option<(&str, &str)> = None;
        for block in self
            .blocks
            .iter()
            .filter(|b| host_matches(&b.patterns, alias))
        {
            for (key, value) in &block.settings {
                match key.as_str() {
                    "hostname" if out.host_name.is_none() => out.host_name = Some(value.clone()),
                    "user" if out.user.is_none() => out.user = Some(value.clone()),
                    "port" if out.port.is_none() => out.port = value.parse().ok(),
                    "identityfile" => out.identity_files.push(value.clone()),
                    "identitiesonly" if identities_only.is_none() => {
                        identities_only = Some(value.eq_ignore_ascii_case("yes"));
                    }
                    "proxyjump" | "proxycommand" if proxy.is_none() => {
                        proxy = Some((key.as_str(), value.as_str()));
                    }
                    _ => {}
                }
            }
        }
        out.identities_only = identities_only.unwrap_or(false);
        if let Some((key, value)) = proxy {
            let is_none = value.trim().is_empty() || value.trim().eq_ignore_ascii_case("none");
            if key == "proxycommand" {
                // Files runs none (13A second round, Y12): kept, so the connection names it.
                if !is_none {
                    out.proxy_command = Some(value.to_owned());
                }
            } else {
                out.proxy_jump = parse_proxy_jump(value);
                if out.proxy_jump.is_empty() && !is_none {
                    out.proxy_jump_unread = Some(value.to_owned());
                }
            }
        }
        out
    }
}

/// `Key value` or `Key=value`, the key in lower case.
fn split_key_value(line: &str) -> Option<(String, &str)> {
    let end = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let key = line[..end].to_ascii_lowercase();
    let rest = line[end..].trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim();
    Some((key, rest))
}

/// Words split at spaces, a double-quoted run being one word.
fn words(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    for c in value.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

fn unquote(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(value)
}

/// Whether `alias` is one of `patterns`: some pattern matches and no `!` pattern does.
fn host_matches(patterns: &[String], alias: &str) -> bool {
    let alias = alias.to_ascii_lowercase();
    let mut matched = false;
    for pattern in patterns {
        let pattern = pattern.to_ascii_lowercase();
        match pattern.strip_prefix('!') {
            Some(excluded) if glob(excluded, &alias) => return false,
            Some(_) => {}
            None => matched |= glob(&pattern, &alias),
        }
    }
    matched
}

/// `*` matches any run of characters, `?` exactly one.
pub(crate) fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        match p.get(pi) {
            Some('*') => {
                star = Some((pi, ti));
                pi += 1;
            }
            Some(&c) if c == '?' || c == t[ti] => {
                pi += 1;
                ti += 1;
            }
            _ => match star {
                // Let the last `*` take one more character and try again.
                Some((sp, st)) => {
                    pi = sp + 1;
                    ti = st + 1;
                    star = Some((sp, st + 1));
                }
                None => return false,
            },
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r#"
# Comments and blank lines are skipped.
Host build
    HostName build.example.com
    User deploy
    Port 2201

Host *.example.com !secret.example.com
    User staff
    IdentityFile ~/.ssh/id_work
    IdentitiesOnly yes

Host nas? "spaced name"
  HostName=192.168.1.20
  IdentityFile "~/.ssh/my key"

Match host foo
    User matched

Host *
    User everyone
    Port 22
    IdentityFile ~/.ssh/id_ed25519
"#;

    #[test]
    fn proxyjump_parses_chain() {
        let config = parse_ssh_config(
            "Host inner\n  ProxyJump admin@bastion:2222,relay\nHost direct\n  ProxyJump none\nHost *\n  ProxyJump everyone-jump\n",
        );
        // The first value wins, as for every setting; hops in the order they're crossed.
        assert_eq!(
            config.resolve("inner").proxy_jump,
            vec![
                JumpHop {
                    user: Some("admin".into()),
                    host: "bastion".into(),
                    port: Some(2222)
                },
                JumpHop {
                    user: None,
                    host: "relay".into(),
                    port: None
                },
            ]
        );
        // `none` turns a jump from a later block off.
        assert!(config.resolve("direct").proxy_jump.is_empty());
        assert_eq!(config.resolve("other").proxy_jump.len(), 1);
        // A bracketed IPv6 address with a port, and an ssh:// form.
        assert_eq!(
            parse_proxy_jump("[fe80::1]:2200,ssh://u@h:22"),
            vec![
                JumpHop {
                    user: None,
                    host: "fe80::1".into(),
                    port: Some(2200)
                },
                JumpHop {
                    user: Some("u".into()),
                    host: "h".into(),
                    port: Some(22)
                },
            ]
        );
        // Nothing usable is no jump.
        assert!(parse_proxy_jump("").is_empty());
        assert!(parse_proxy_jump("host:notaport").is_empty());
        // 13A fix X15: a value that doesn't read is kept, so the connection can refuse
        // and name it; none, or no ProxyJump, is no such value.
        let config = parse_ssh_config(
            "Host bad\n  ProxyJump host:notaport\nHost off\n  ProxyJump none\nHost *\n  User u\n",
        );
        assert_eq!(
            config.resolve("bad").proxy_jump_unread.as_deref(),
            Some("host:notaport")
        );
        assert!(config.resolve("bad").proxy_jump.is_empty());
        assert_eq!(config.resolve("off").proxy_jump_unread, None);
        assert_eq!(config.resolve("plain").proxy_jump_unread, None);
    }

    #[test]
    fn a_proxy_command_is_kept_so_the_connection_can_name_it() {
        // 13A second round, Y12: whichever of ProxyJump and ProxyCommand comes first wins,
        // as in OpenSSH; `none` is none.
        let config = parse_ssh_config(
            "Host tunnel\n  ProxyCommand ssh -W %h:%p bastion\n  ProxyJump relay\nHost jumped\n  ProxyJump relay\n  ProxyCommand nc %h %p\nHost off\n  ProxyCommand none\n  ProxyJump relay\n",
        );
        let tunnel = config.resolve("tunnel");
        assert_eq!(
            tunnel.proxy_command.as_deref(),
            Some("ssh -W %h:%p bastion")
        );
        assert!(
            tunnel.proxy_jump.is_empty(),
            "the later ProxyJump is passed over"
        );
        let jumped = config.resolve("jumped");
        assert_eq!(jumped.proxy_command, None);
        assert_eq!(jumped.proxy_jump.len(), 1);
        let off = config.resolve("off");
        assert_eq!(off.proxy_command, None);
        assert!(off.proxy_jump.is_empty(), "ProxyCommand none came first");
        assert_eq!(config.resolve("plain").proxy_command, None);
    }

    #[test]
    fn config_first_match_wins_and_wildcards_work() {
        let config = parse_ssh_config(CONFIG);
        // The first block's values win; later matching blocks fill what's left.
        assert_eq!(
            config.resolve("build"),
            HostSettings {
                host_name: Some("build.example.com".to_owned()),
                user: Some("deploy".to_owned()),
                port: Some(2201),
                identity_files: vec!["~/.ssh/id_ed25519".to_owned()],
                identities_only: false,
                proxy_jump: Vec::new(),
                proxy_jump_unread: None,
                proxy_command: None,
            }
        );
        // `*` matches any run of characters, and identity files add up in order.
        let work = config.resolve("git.example.com");
        assert_eq!(work.user.as_deref(), Some("staff"));
        assert_eq!(work.host_name, None);
        assert_eq!(work.identity_files, ["~/.ssh/id_work", "~/.ssh/id_ed25519"]);
        assert!(work.identities_only);
        // `!` keeps a host out of a block it would otherwise match.
        assert_eq!(
            config.resolve("secret.example.com").user.as_deref(),
            Some("everyone")
        );
        // `?` is one character; `Key=Value` and quoted values read too.
        let nas = config.resolve("nas1");
        assert_eq!(nas.host_name.as_deref(), Some("192.168.1.20"));
        assert_eq!(nas.identity_files[0], "~/.ssh/my key");
        assert_eq!(config.resolve("nas12").host_name, None);
        assert_eq!(
            config.resolve("spaced name").host_name.as_deref(),
            Some("192.168.1.20")
        );
        // A Match block is skipped, not applied to every host.
        assert_eq!(config.resolve("foo").user.as_deref(), Some("everyone"));
        // Keys don't care about case; host names don't either.
        let upper = parse_ssh_config("HOST Box\n  hostname box.lan\n  PORT 2222\n");
        assert_eq!(upper.resolve("box").port, Some(2222));
        assert_eq!(upper.resolve("BOX").host_name.as_deref(), Some("box.lan"));
        // Nothing for a host no block names.
        assert_eq!(upper.resolve("other"), HostSettings::default());
    }

    #[test]
    fn settings_before_any_host_apply_to_every_host() {
        let config = parse_ssh_config("User early\nHost a\n  User late\n");
        assert_eq!(config.resolve("a").user.as_deref(), Some("early"));
        assert_eq!(config.resolve("b").user.as_deref(), Some("early"));
    }
}
