//! Link in the app (DESIGN FR-17, 7.9): this PC's identity for Settings, Link, and the
//! PCs allowed to see and drive it, read from and written to state.toml.

use files_core::IpcError;
use files_link::{Allowed, Peer, Peers};
use files_settings::{DataDir, EditError, LinkPeerState, State};
use serde::{Deserialize, Serialize};

use crate::AppState;

/// This PC's Link identity, as Settings, Link shows it.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LinkIdentityDto {
    /// 32 base32 characters (DESIGN 7.9).
    pub fingerprint: String,
    /// What another PC types in the Id box.
    pub id: String,
    /// Where link.key is.
    pub key_path: String,
}

/// This PC's identity; link.key is made the first time it is asked for.
#[tauri::command(async)]
pub fn link_identity(state: tauri::State<'_, AppState>) -> Result<LinkIdentityDto, IpcError> {
    let path = state.settings.dir().link_key();
    let identity = files_link::Identity::load_or_create(&path)?;
    Ok(LinkIdentityDto {
        fingerprint: identity.fingerprint(),
        id: identity.id(),
        key_path: path.display().to_string(),
    })
}

/// A PC allowed to see and drive this one, as Settings, Link lists it.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LinkPeerDto {
    pub id: String,
    pub name: String,
    pub fingerprint: String,
    /// Never asked again; else asked each time.
    pub always: bool,
    /// When it last connected, in ms since 1970.
    #[specta(type = Option<u32>)]
    pub last_seen_ms: Option<i64>,
}

/// One PC, by its id.
#[derive(Debug, Clone, Deserialize, specta::Type)]
pub struct LinkPeerRequest {
    pub id: String,
}

/// `peers` as Settings, Link lists them.
pub fn peer_rows(peers: &Peers) -> Vec<LinkPeerDto> {
    peers
        .list()
        .iter()
        .map(|peer| LinkPeerDto {
            id: peer.id.clone(),
            name: peer.name.clone(),
            fingerprint: peer.fingerprint(),
            always: peer.allowed == Allowed::Always,
            last_seen_ms: peer.last_seen_ms,
        })
        .collect()
}

/// The PCs state.toml lists now (read fresh, so a hand edit counts).
pub fn read_peers(dir: &DataDir) -> Peers {
    peers_from_state(&State::load(dir).0.link.peer)
}

/// Forgets the PC with `id` in state.toml; false when it wasn't there. It is asked again
/// the next time it wants to see and drive this PC.
pub fn forget_peer(dir: &DataDir, id: &str) -> Result<bool, EditError> {
    let mut peers = read_peers(dir);
    if !peers.forget(id) {
        return Ok(false);
    }
    files_settings::save_link_peers(dir, &peers_to_state(&peers))?;
    Ok(true)
}

/// The PCs allowed to see and drive this one.
#[tauri::command(async)]
pub fn link_peers(state: tauri::State<'_, AppState>) -> Vec<LinkPeerDto> {
    peer_rows(&read_peers(state.settings.dir()))
}

/// Forgets a PC: it is asked again next time. The list as it is now comes back.
#[tauri::command(async)]
pub fn link_peer_forget(
    state: tauri::State<'_, AppState>,
    request: LinkPeerRequest,
) -> Result<Vec<LinkPeerDto>, IpcError> {
    let dir = state.settings.dir();
    forget_peer(dir, &request.id).map_err(crate::commands::settings::to_ipc_error)?;
    Ok(peer_rows(&read_peers(dir)))
}

/// The PCs state.toml's `[[link.peer]]` lists. An entry whose key is no 32-byte key, or
/// whose `allowed` Files doesn't know, is left out; its id and fingerprint come from its
/// key, whatever the file says.
pub fn peers_from_state(entries: &[LinkPeerState]) -> Peers {
    Peers::new(
        entries
            .iter()
            .filter_map(|entry| {
                let public_key = files_link::decode_public_key(&entry.pubkey)?;
                let allowed = Allowed::named(&entry.allowed)?;
                let last_seen_ms = entry
                    .last_seen
                    .as_ref()
                    .and_then(files_settings::unix_ms_of);
                Some(Peer::new(public_key, &entry.name, allowed, last_seen_ms))
            })
            .collect(),
    )
}

/// `peers` as state.toml's `[[link.peer]]` writes them (DESIGN 8.3).
pub fn peers_to_state(peers: &Peers) -> Vec<LinkPeerState> {
    peers
        .list()
        .iter()
        .map(|peer| LinkPeerState {
            id: peer.id.clone(),
            name: peer.name.clone(),
            pubkey: files_link::encode_public_key(&peer.public_key),
            fingerprint: peer.fingerprint(),
            allowed: peer.allowed.name().to_owned(),
            last_seen: peer.last_seen_ms.map(files_settings::datetime_from_unix_ms),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peers_go_to_state_toml_and_back_and_damaged_entries_are_left_out() {
        let office = files_link::Identity::from_seed([3; 32]);
        let mut peers = Peers::default();
        peers.pin(Peer::new(
            office.public_key(),
            "office-pc",
            Allowed::Always,
            Some(1_766_426_400_000),
        ));
        let written = peers_to_state(&peers);
        assert_eq!(written.len(), 1);
        assert_eq!(written[0].id, office.id());
        assert_eq!(written[0].fingerprint, office.fingerprint());
        assert_eq!(written[0].allowed, "always");
        assert_eq!(peers_from_state(&written), peers);
        let mut damaged = written.clone();
        damaged.push(LinkPeerState {
            pubkey: "not a key".into(),
            ..written[0].clone()
        });
        damaged.push(LinkPeerState {
            allowed: "sometimes".into(),
            ..written[0].clone()
        });
        // A hand-edited id or fingerprint doesn't name another PC: the key decides.
        damaged[0].id = "aaaaaaaaaaaaaaaa".into();
        damaged[0].fingerprint = "A".repeat(32);
        assert_eq!(peers_from_state(&damaged), peers);
    }

    #[test]
    fn forgetting_a_peer_takes_it_out_of_state_toml() {
        let d = tempfile::tempdir().unwrap();
        let dir = files_settings::DataDir::at(d.path());
        let office = files_link::Identity::from_seed([4; 32]);
        let laptop = files_link::Identity::from_seed([5; 32]);
        let mut peers = Peers::default();
        for (who, name) in [(&office, "office-pc"), (&laptop, "laptop")] {
            peers.pin(Peer::new(who.public_key(), name, Allowed::Always, None));
        }
        files_settings::save_link_peers(&dir, &peers_to_state(&peers)).unwrap();
        let listed = peer_rows(&read_peers(&dir));
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].name, "office-pc");
        assert_eq!(listed[0].fingerprint, office.fingerprint());
        assert!(listed[0].always);
        assert!(forget_peer(&dir, &office.id()).unwrap());
        let left = read_peers(&dir);
        assert!(!left.allows(&office.public_key()));
        assert!(left.allows(&laptop.public_key()));
        assert!(!forget_peer(&dir, &office.id()).unwrap(), "gone already");
    }
}
