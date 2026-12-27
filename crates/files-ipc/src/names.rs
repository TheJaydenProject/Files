//! Pipe names (DESIGN §7.3): `\\.\pipe\io.github.thejaydenproject.files.<role>.<sid-hash>`,
//! the hash being the first 16 hex digits of SHA-256 of the user's SID, so other people
//! on the PC never collide.

const PREFIX: &str = r"\\.\pipe\io.github.thejaydenproject.files.";

/// The pipe for `role` (`main`, `capture`, `admin-<nonce>`) of the user `sid_hash` names.
pub fn pipe_name(role: &str, sid_hash: &str) -> String {
    format!("{PREFIX}{role}.{sid_hash}")
}

/// The first 16 hex digits of SHA-256 of `sid`.
pub fn sid_hash(sid: &str) -> String {
    files_win::sha256(sid.as_bytes())[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `name` is an elevated helper's pipe for this user: `…files.admin-<hex>.<sid_hash>`.
pub fn is_admin_pipe(name: &str, sid_hash: &str) -> bool {
    let Some(rest) = name
        .strip_prefix(PREFIX)
        .and_then(|r| r.strip_prefix("admin-"))
    else {
        return false;
    };
    let Some((nonce, hash)) = rest.split_once('.') else {
        return false;
    };
    (1..=32).contains(&nonce.len())
        && nonce.chars().all(|c| c.is_ascii_hexdigit())
        && hash == sid_hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_carry_the_role_and_the_users_hash() {
        let hash = sid_hash("S-1-5-21-1-2-3-1001");
        assert_eq!(hash.len(), 16);
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
        let name = pipe_name("admin-00ff", &hash);
        assert_eq!(
            name,
            format!(r"\\.\pipe\io.github.thejaydenproject.files.admin-00ff.{hash}")
        );
        assert!(is_admin_pipe(&name, &hash));
        assert!(!is_admin_pipe(&pipe_name("main", &hash), &hash));
        assert!(!is_admin_pipe(&name, &sid_hash("S-1-5-21-9")));
        assert!(!is_admin_pipe(&pipe_name("admin-xyz", &hash), &hash));
        assert!(!is_admin_pipe(r"\\.\pipe\elsewhere", &hash));
    }
}
