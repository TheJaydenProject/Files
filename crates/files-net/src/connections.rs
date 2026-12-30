//! Saved connections (DESIGN 8.2 `[[connection]]`, Part II "Remote folders"): the rules a
//! hand-written entry must keep, with Files' words for each one it breaks.

use std::collections::BTreeMap;

/// What a connection reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnKind {
    Ssh,
    Smb,
    Webdav,
    /// Another PC running Files (Slice 11).
    Link,
}

impl ConnKind {
    /// The name config.toml and Credential Manager targets use: `ssh`, `smb`, `webdav`,
    /// `link`.
    pub fn as_str(self) -> &'static str {
        match self {
            ConnKind::Ssh => "ssh",
            ConnKind::Smb => "smb",
            ConnKind::Webdav => "webdav",
            ConnKind::Link => "link",
        }
    }
}

/// One saved connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    /// Unique among the saved connections.
    pub id: String,
    pub kind: ConnKind,
    /// What the person calls it.
    pub name: String,
    /// SSH: a name or address; WebDAV: an address beginning https:// or http://; SMB: a
    /// server or share; Link: the other PC's id.
    pub host: String,
    pub user: String,
    pub port: Option<u16>,
    /// The folder it opens, when not the home folder.
    pub path: Option<String>,
    /// Extra settings by name; never a secret.
    pub options: BTreeMap<String, String>,
}

/// A connection, or one of its options, that was left out, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnProblem {
    pub id: String,
    pub message: String,
}

/// Option names that hold a secret, which config.toml never keeps (Part II).
const SECRET_WORDS: [&str; 6] = ["passwd", "pwd", "pass", "passphrase", "secret", "token"];

/// The connections that keep the rules, in order, and a problem for each entry or option
/// left out. A later entry with an id already taken is left out; an option that breaks
/// the rules is dropped from its connection, which stays.
///
/// A host holding `user:password@` is left out whole: a password never sits in config.toml.
fn has_password_part(host: &str) -> bool {
    let rest = host.split_once("://").map_or(host, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    authority
        .rsplit_once('@')
        .is_some_and(|(user, _)| user.contains(':'))
}

pub fn validate_connections(raw: &[Connection]) -> (Vec<Connection>, Vec<ConnProblem>) {
    let mut kept: Vec<Connection> = Vec::new();
    let mut problems = Vec::new();
    for entry in raw {
        let label = label_of(entry);
        let left_out = |why: String| ConnProblem {
            id: entry.id.clone(),
            message: format!("Connection \"{label}\" in config.toml was left out: {why}."),
        };
        let id = entry.id.trim();
        if id.is_empty() {
            problems.push(left_out("it has no id".to_owned()));
            continue;
        }
        if kept.iter().any(|c| c.id.trim().eq_ignore_ascii_case(id)) {
            problems.push(left_out(format!("its id \"{id}\" is used twice")));
            continue;
        }
        let host = entry.host.trim();
        if has_password_part(host) {
            problems.push(left_out(
                "no secret is written to the config. Files keeps passwords in Windows \
                 Credential Manager"
                    .to_owned(),
            ));
            continue;
        }
        if entry.kind == ConnKind::Ssh && (host.is_empty() || host.contains(char::is_whitespace)) {
            problems.push(left_out(
                "its host must be a name or address with no spaces".to_owned(),
            ));
            continue;
        }
        if entry.kind == ConnKind::Webdav && !is_http(host) {
            problems.push(left_out(
                "a WebDAV address begins https:// or http://".to_owned(),
            ));
            continue;
        }
        if host.is_empty() {
            problems.push(left_out("it has no address".to_owned()));
            continue;
        }
        let mut options = std::collections::BTreeMap::new();
        for (name, value) in &entry.options {
            let why = if !is_option_name(name) {
                Some("option names are letters, digits, _ and - only".to_owned())
            } else if looks_like_secret(name) {
                Some(
                    "no secret is written to the config. Files keeps passwords in Windows \
                     Credential Manager"
                        .to_owned(),
                )
            } else if options
                .keys()
                .any(|known: &String| known.eq_ignore_ascii_case(name))
            {
                Some("it is given twice".to_owned())
            } else {
                None
            };
            match why {
                Some(why) => problems.push(ConnProblem {
                    id: entry.id.clone(),
                    message: format!(
                        "Connection \"{label}\" in config.toml: the option {} was left out: \
                         {why}.",
                        shown_name(name)
                    ),
                }),
                None => {
                    options.insert(name.clone(), value.clone());
                }
            }
        }
        kept.push(Connection {
            options,
            ..entry.clone()
        });
    }
    (kept, problems)
}

/// What a message calls the entry: its name, else its id, else its host.
fn label_of(entry: &Connection) -> &str {
    [&entry.name, &entry.id, &entry.host]
        .into_iter()
        .find(|s| !s.is_empty())
        .map_or("", String::as_str)
}

fn is_http(address: &str) -> bool {
    let lower = address.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

fn is_option_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// A secret's name: one of the words, as the whole name or one of its `_`/`-` parts, or a
/// longer secret word anywhere in it ("Password", "client_secret").
fn looks_like_secret(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower
        .split(['_', '-'])
        .any(|part| SECRET_WORDS.contains(&part))
        || ["password", "passwd", "passphrase", "secret", "token"]
            .iter()
            .any(|word| lower.contains(word))
}

/// A name as a message shows it: as it is when it keeps the rules, quoted and escaped when
/// it holds a space or a control character.
fn shown_name(name: &str) -> String {
    if is_option_name(name) {
        name.to_owned()
    } else {
        format!("{name:?}")
    }
}

impl ConnKind {
    /// The kind config.toml names, ignoring case; None for any other word.
    pub fn from_name(name: &str) -> Option<ConnKind> {
        match name.trim().to_ascii_lowercase().as_str() {
            "ssh" => Some(ConnKind::Ssh),
            "smb" => Some(ConnKind::Smb),
            "webdav" => Some(ConnKind::Webdav),
            "link" => Some(ConnKind::Link),
            _ => None,
        }
    }
}

/// The problem for an entry whose kind is none Files knows.
pub fn unknown_kind_problem(id: &str, name: &str, kind: &str) -> ConnProblem {
    let label = if name.is_empty() { id } else { name };
    ConnProblem {
        id: id.to_owned(),
        message: format!(
            "Connection \"{label}\" in config.toml was left out: its kind \"{kind}\" isn't ssh, \
             smb, webdav or link."
        ),
    }
}

/// An id for a connection named `name`: its letters and digits in lower case joined by
/// dashes, made unique among `taken` (compared ignoring case).
pub fn new_connection_id(name: &str, taken: &[&str]) -> String {
    let words: Vec<String> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let base = if words.is_empty() {
        "connection".to_owned()
    } else {
        words.join("-")
    };
    let is_taken = |id: &str| taken.iter().any(|t| t.eq_ignore_ascii_case(id));
    if !is_taken(&base) {
        return base;
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|id| !is_taken(id))
        .unwrap_or(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn(id: &str, kind: ConnKind, host: &str) -> Connection {
        Connection {
            id: id.to_owned(),
            kind,
            name: format!("{id} name"),
            host: host.to_owned(),
            user: "me".to_owned(),
            port: None,
            path: None,
            options: BTreeMap::new(),
        }
    }

    fn ids(kept: &[Connection]) -> Vec<&str> {
        kept.iter().map(|c| c.id.as_str()).collect()
    }

    #[test]
    fn duplicate_ids_are_left_out_with_message() {
        let raw = [
            conn("home", ConnKind::Ssh, "server.example.com"),
            conn("work", ConnKind::Ssh, "work.example.com"),
            conn("home", ConnKind::Ssh, "other.example.com"),
        ];
        let (kept, problems) = validate_connections(&raw);
        // The first keeps its id; the later one is left out.
        assert_eq!(ids(&kept), ["home", "work"]);
        assert_eq!(kept[0].host, "server.example.com");
        assert_eq!(
            problems,
            [ConnProblem {
                id: "home".to_owned(),
                message: "Connection \"home name\" in config.toml was left out: its id \"home\" \
                          is used twice."
                    .to_owned(),
            }]
        );
        // An entry with no id can't be told apart either.
        let (kept, problems) = validate_connections(&[conn(" ", ConnKind::Ssh, "h")]);
        assert!(kept.is_empty());
        assert_eq!(
            problems[0].message,
            "Connection \"  name\" in config.toml was left out: it has no id."
        );
    }

    #[test]
    fn ssh_host_with_spaces_is_rejected() {
        let raw = [
            conn("a", ConnKind::Ssh, "server example.com"),
            conn("b", ConnKind::Ssh, ""),
            conn("c", ConnKind::Ssh, "server.example.com"),
            conn("d", ConnKind::Ssh, "192.168.1.20"),
        ];
        let (kept, problems) = validate_connections(&raw);
        assert_eq!(ids(&kept), ["c", "d"]);
        assert_eq!(problems.len(), 2);
        assert_eq!(
            problems[0].message,
            "Connection \"a name\" in config.toml was left out: its host must be a name or \
             address with no spaces."
        );
        assert_eq!(problems[1].id, "b");
    }

    #[test]
    fn webdav_needs_http_or_https() {
        let raw = [
            conn("a", ConnKind::Webdav, "dav.example.com/files"),
            conn("b", ConnKind::Webdav, "ftp://dav.example.com"),
            conn("c", ConnKind::Webdav, "https://dav.example.com/files"),
            conn("d", ConnKind::Webdav, "HTTP://intranet/dav"),
        ];
        let (kept, problems) = validate_connections(&raw);
        assert_eq!(ids(&kept), ["c", "d"]);
        assert_eq!(
            problems[0].message,
            "Connection \"a name\" in config.toml was left out: a WebDAV address begins \
             https:// or http://."
        );
        assert_eq!(problems[1].id, "b");
    }

    #[test]
    fn a_password_written_into_a_host_leaves_the_connection_out() {
        for (kind, host) in [
            (ConnKind::Webdav, "https://me:hunter2@dav.example.com/files"),
            (ConnKind::Ssh, "me:hunter2@box.lan"),
        ] {
            let (kept, problems) = validate_connections(&[conn("a", kind, host)]);
            assert!(kept.is_empty(), "{host}");
            assert_eq!(
                problems[0].message,
                "Connection \"a name\" in config.toml was left out: no secret is written to \
                 the config. Files keeps passwords in Windows Credential Manager.",
                "{host}"
            );
        }
    }

    #[test]
    fn secret_looking_options_are_refused() {
        for name in ["passwd", "pwd", "pass", "passphrase", "secret", "token"] {
            let mut c = conn("a", ConnKind::Ssh, "server.example.com");
            c.options.insert(name.to_owned(), "hunter2".to_owned());
            c.options.insert("compression".to_owned(), "yes".to_owned());
            let (kept, problems) = validate_connections(&[c]);
            // The connection stays; the secret never does.
            assert_eq!(ids(&kept), ["a"], "{name}");
            assert!(!kept[0].options.contains_key(name), "{name} was kept");
            assert_eq!(kept[0].options["compression"], "yes");
            assert_eq!(
                problems,
                [ConnProblem {
                    id: "a".to_owned(),
                    message: format!(
                        "Connection \"a name\" in config.toml: the option {name} was left \
                         out: no secret is written to the config. Files keeps passwords in \
                         Windows Credential Manager."
                    ),
                }],
                "{name}"
            );
        }
        // Spelled another way, it is still a secret.
        for name in ["Password", "api_token", "SSH-PASS", "client_secret"] {
            let mut c = conn("a", ConnKind::Webdav, "https://dav.example.com");
            c.options.insert(name.to_owned(), "x".to_owned());
            let (kept, problems) = validate_connections(&[c]);
            assert!(kept[0].options.is_empty(), "{name} was kept");
            assert_eq!(problems.len(), 1, "{name}");
        }
        // A word that merely holds the letters is no secret.
        let mut c = conn("a", ConnKind::Ssh, "h");
        c.options.insert("compass".to_owned(), "n".to_owned());
        let (kept, problems) = validate_connections(&[c]);
        assert_eq!(kept[0].options.len(), 1);
        assert!(problems.is_empty());
    }

    #[test]
    fn kinds_read_by_name_and_an_unknown_kind_is_left_out_with_message() {
        assert_eq!(ConnKind::from_name("SSH"), Some(ConnKind::Ssh));
        assert_eq!(ConnKind::from_name("webdav"), Some(ConnKind::Webdav));
        assert_eq!(ConnKind::from_name("smb"), Some(ConnKind::Smb));
        assert_eq!(ConnKind::from_name("link"), Some(ConnKind::Link));
        assert_eq!(ConnKind::from_name("ftp"), None);
        assert_eq!(
            unknown_kind_problem("x", "My FTP", "ftp"),
            ConnProblem {
                id: "x".to_owned(),
                message: "Connection \"My FTP\" in config.toml was left out: its kind \"ftp\" \
                          isn't ssh, smb, webdav or link."
                    .to_owned(),
            }
        );
    }

    #[test]
    fn a_new_connection_gets_an_id_from_its_name_that_no_other_has() {
        assert_eq!(new_connection_id("Home server", &[]), "home-server");
        assert_eq!(
            new_connection_id("Home server", &["home-server", "home-server-2"]),
            "home-server-3"
        );
        assert_eq!(new_connection_id("  ", &[]), "connection");
        assert_eq!(new_connection_id("Café ☕ NAS!", &[]), "caf-nas");
        // Ids compare ignoring case, as names do.
        assert_eq!(new_connection_id("Work", &["WORK"]), "work-2");
    }

    #[test]
    fn option_names_are_letters_digits_underscore_and_dash_given_once() {
        let mut c = conn("a", ConnKind::Ssh, "h");
        c.options.insert("server alive".to_owned(), "1".to_owned());
        c.options.insert("bad\u{7}".to_owned(), "1".to_owned());
        c.options.insert("Keep-Alive".to_owned(), "30".to_owned());
        c.options.insert("keep-alive".to_owned(), "60".to_owned());
        c.options.insert("port_2".to_owned(), "1".to_owned());
        let (kept, problems) = validate_connections(&[c]);
        let names: Vec<&str> = kept[0].options.keys().map(String::as_str).collect();
        // BTreeMap order: the capitalised spelling comes first and keeps the name.
        assert_eq!(names, ["Keep-Alive", "port_2"]);
        let messages: Vec<&str> = problems.iter().map(|p| p.message.as_str()).collect();
        assert_eq!(
            messages,
            [
                "Connection \"a name\" in config.toml: the option \"bad\\u{7}\" was left out: \
                 option names are letters, digits, _ and - only.",
                "Connection \"a name\" in config.toml: the option keep-alive was left out: it \
                 is given twice.",
                "Connection \"a name\" in config.toml: the option \"server alive\" was left \
                 out: option names are letters, digits, _ and - only.",
            ]
        );
    }
}
