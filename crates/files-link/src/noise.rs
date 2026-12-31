//! Noise sessions (DESIGN 7.9, D-28): `Noise_XX_25519_ChaChaPoly_BLAKE2s` with each side's
//! static key the X25519 form of its Ed25519 identity. In the handshake each side also
//! sends its Ed25519 public key, encrypted, and the other checks that it stands for the
//! Noise key that side proved it holds. After that every message is encrypted and
//! checked; a frame that fails the check ends the session.

use std::time::Duration;

use zeroize::Zeroizing;

use crate::LinkError;
use crate::codec::{Decoder, Message, encode};
use crate::identity::{Identity, fingerprint_of, noise_public_of};
use crate::transport::Frames;

pub(crate) const PATTERN: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";
/// Bound into the handshake, so two different versions of the protocol never agree.
pub(crate) const PROLOGUE: &[u8] = b"files-link 1";
/// The longest Noise message, and the tag ChaChaPoly adds to each.
pub(crate) const MAX_NOISE: usize = 65_535;
const TAG: usize = 16;
/// The most message bytes one Noise frame carries.
const MAX_PLAIN: usize = MAX_NOISE - TAG;
/// A handshake not done by then is given up.
const HANDSHAKE_WITHIN: Duration = Duration::from_secs(10);

fn noise_error(stage: &str, e: snow::Error) -> LinkError {
    LinkError::Protocol(format!("the Noise handshake failed at {stage}: {e}"))
}

/// A Noise handshake state for `me`, as the side that starts (`initiator`) or answers.
fn handshake_state(me: &Identity, initiator: bool) -> Result<snow::HandshakeState, LinkError> {
    let secret = Zeroizing::new(me.noise_secret());
    let params = PATTERN
        .parse()
        .map_err(|e| noise_error("its parameters", e))?;
    let builder = snow::Builder::new(params)
        .local_private_key(secret.as_slice())
        .and_then(|b| b.prologue(PROLOGUE))
        .map_err(|e| noise_error("its keys", e))?;
    if initiator {
        builder.build_initiator()
    } else {
        builder.build_responder()
    }
    .map_err(|e| noise_error("its start", e))
}

/// The Ed25519 key the other side named in its handshake `payload`, checked against the
/// Noise key it proved it holds; a PC holding one key can't pass as another.
fn checked_identity(payload: &[u8], remote_static: Option<&[u8]>) -> Result<[u8; 32], LinkError> {
    let claimed = <[u8; 32]>::try_from(payload)
        .map_err(|_| LinkError::Protocol("the other PC named no Link key".into()))?;
    let noise = noise_public_of(&claimed)
        .ok_or_else(|| LinkError::Protocol("the other PC's Link key isn't a key".into()))?;
    if remote_static != Some(noise.as_slice()) {
        return Err(LinkError::Protocol(
            "the other PC's Link key isn't the one it holds".into(),
        ));
    }
    Ok(claimed)
}

/// Starts a session over `frames` as the side that dials (the viewer).
pub async fn handshake_initiator(frames: Frames, me: &Identity) -> Result<NoiseSession, LinkError> {
    let checked = handshake_initiator_checked(frames, me, |_| None::<std::convert::Infallible>);
    match checked.await? {
        Ok(session) => Ok(session),
        Err(never) => match never {},
    }
}

/// `handshake_initiator`, with `check` judging the key the other side proved it holds
/// before this side sends its own: when it says why not (`Some`), the handshake stops
/// there, so a PC that isn't the one meant never learns this PC's key, fingerprint or id.
pub async fn handshake_initiator_checked<T>(
    frames: Frames,
    me: &Identity,
    check: impl FnOnce(&[u8; 32]) -> Option<T>,
) -> Result<Result<NoiseSession, T>, LinkError> {
    tokio::time::timeout(HANDSHAKE_WITHIN, initiate(frames, me, check))
        .await
        .map_err(|_| LinkError::Protocol("no Noise handshake within 10 seconds".into()))?
}

async fn initiate<T>(
    mut frames: Frames,
    me: &Identity,
    check: impl FnOnce(&[u8; 32]) -> Option<T>,
) -> Result<Result<NoiseSession, T>, LinkError> {
    let mut handshake = handshake_state(me, true)?;
    let (mut out, mut payload) = (vec![0; MAX_NOISE], vec![0; MAX_NOISE]);
    // -> e
    let written = handshake
        .write_message(&[], &mut out)
        .map_err(|e| noise_error("its first message", e))?;
    frames.send(out[..written].to_vec()).await?;
    // <- e, ee, s, es: the host's key, in its payload.
    let reply = frames.recv().await?;
    let read = handshake
        .read_message(&reply, &mut payload)
        .map_err(|e| noise_error("the answer", e))?;
    let remote = checked_identity(&payload[..read], handshake.get_remote_static())?;
    if let Some(refused) = check(&remote) {
        frames.close();
        return Ok(Err(refused));
    }
    // -> s, se: this side's key.
    let written = handshake
        .write_message(&me.public_key(), &mut out)
        .map_err(|e| noise_error("the last message", e))?;
    frames.send(out[..written].to_vec()).await?;
    let state = handshake
        .into_transport_mode()
        .map_err(|e| noise_error("its end", e))?;
    Ok(Ok(NoiseSession::new(frames, state, remote)))
}

/// Answers a session over `frames` as the side dialled (the host).
pub async fn handshake_responder(frames: Frames, me: &Identity) -> Result<NoiseSession, LinkError> {
    tokio::time::timeout(HANDSHAKE_WITHIN, respond(frames, me))
        .await
        .map_err(|_| LinkError::Protocol("no Noise handshake within 10 seconds".into()))?
}

async fn respond(mut frames: Frames, me: &Identity) -> Result<NoiseSession, LinkError> {
    let mut handshake = handshake_state(me, false)?;
    let (mut out, mut payload) = (vec![0; MAX_NOISE], vec![0; MAX_NOISE]);
    // <- e
    let first = frames.recv().await?;
    handshake
        .read_message(&first, &mut payload)
        .map_err(|e| noise_error("the first message", e))?;
    // -> e, ee, s, es: this side's key.
    let written = handshake
        .write_message(&me.public_key(), &mut out)
        .map_err(|e| noise_error("the answer", e))?;
    frames.send(out[..written].to_vec()).await?;
    // <- s, se: the viewer's key, in its payload.
    let last = frames.recv().await?;
    let read = handshake
        .read_message(&last, &mut payload)
        .map_err(|e| noise_error("the last message", e))?;
    let remote = checked_identity(&payload[..read], handshake.get_remote_static())?;
    let state = handshake
        .into_transport_mode()
        .map_err(|e| noise_error("its end", e))?;
    Ok(NoiseSession::new(frames, state, remote))
}

/// A session after its handshake: messages go out encrypted and come in checked.
pub struct NoiseSession {
    frames: Frames,
    state: snow::TransportState,
    decoder: Decoder,
    remote_public_key: [u8; 32],
    closed: bool,
    out: Vec<u8>,
    plain: Vec<u8>,
}

impl std::fmt::Debug for NoiseSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoiseSession")
            .field("remote", &fingerprint_of(&self.remote_public_key))
            .field("closed", &self.closed)
            .finish_non_exhaustive()
    }
}

impl NoiseSession {
    fn new(frames: Frames, state: snow::TransportState, remote: [u8; 32]) -> NoiseSession {
        NoiseSession {
            frames,
            state,
            decoder: Decoder::default(),
            remote_public_key: remote,
            closed: false,
            out: vec![0; MAX_NOISE],
            plain: vec![0; MAX_NOISE],
        }
    }

    /// The other PC's Ed25519 public key, as the handshake proved it.
    pub fn remote_public_key(&self) -> [u8; 32] {
        self.remote_public_key
    }

    /// Frames still waiting to go out: how far behind the network is.
    pub fn queued(&self) -> usize {
        self.frames.queued()
    }

    /// Sends `message`, in as many Noise frames as it takes.
    pub async fn send(&mut self, message: &Message) -> Result<(), LinkError> {
        if self.closed {
            return Err(LinkError::Closed);
        }
        let bytes = encode(message)?;
        for piece in bytes.chunks(MAX_PLAIN) {
            let written = self
                .state
                .write_message(piece, &mut self.out)
                .map_err(|e| LinkError::Protocol(format!("a message couldn't be sealed: {e}")))?;
            if let Err(e) = self.frames.send(self.out[..written].to_vec()).await {
                self.close();
                return Err(e);
            }
        }
        Ok(())
    }

    /// The next message. A frame that fails Noise's check gives `Tampered` and ends the
    /// session; after that, and once the other side has gone, it gives `Closed`.
    pub async fn recv(&mut self) -> Result<Message, LinkError> {
        self.recv_within(crate::codec::MAX_MESSAGE).await
    }

    /// `recv`, ending the session on a message longer than `most` bytes, refused as soon
    /// as its length arrives (a hello from a PC not yet allowed in).
    pub async fn recv_within(&mut self, most: usize) -> Result<Message, LinkError> {
        loop {
            if self.closed {
                return Err(LinkError::Closed);
            }
            match self.decoder.next_within(most) {
                Ok(Some(message)) => return Ok(message),
                Ok(None) => {}
                Err(e) => {
                    self.close();
                    return Err(e);
                }
            }
            let frame = match self.frames.recv().await {
                Ok(frame) => frame,
                Err(e) => {
                    self.close();
                    return Err(e);
                }
            };
            if frame.len() > MAX_NOISE {
                self.close();
                return Err(LinkError::Protocol(format!(
                    "a frame of {} bytes is longer than any Noise message",
                    frame.len()
                )));
            }
            match self.state.read_message(&frame, &mut self.plain) {
                Ok(read) => self.decoder.push(&self.plain[..read]),
                Err(_) => {
                    self.close();
                    return Err(LinkError::Tampered);
                }
            }
        }
    }

    /// Ends the session both ways; the other side hears `Closed`.
    pub fn close(&mut self) {
        self.closed = true;
        self.frames.close();
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::mpsc;

    use super::*;
    use crate::codec::tests::every_message;

    /// Frames from `from` reach `to`, each passed through `change` (with its number) on
    /// the way, as a relay or the network could do to them.
    fn tap(
        mut from: mpsc::Receiver<Vec<u8>>,
        to: mpsc::Sender<Vec<u8>>,
        change: impl Fn(usize, Vec<u8>) -> Vec<Vec<u8>> + Send + 'static,
    ) {
        tokio::spawn(async move {
            let mut number = 0;
            while let Some(frame) = from.recv().await {
                for passed in change(number, frame) {
                    if to.send(passed).await.is_err() {
                        return;
                    }
                }
                number += 1;
            }
        });
    }

    /// A viewer and a host after their handshake, the viewer's frames going through
    /// `change` (the viewer sends handshake frames 0 and 1, then its messages from 2 on).
    async fn sessions_through(
        change: impl Fn(usize, Vec<u8>) -> Vec<Vec<u8>> + Send + 'static,
    ) -> (NoiseSession, NoiseSession) {
        let (viewer_out, tap_in) = mpsc::channel(16);
        let (tap_out, host_in) = mpsc::channel(16);
        let (host_out, viewer_in) = mpsc::channel(16);
        tap(tap_in, tap_out, change);
        let viewer = Identity::from_seed([10; 32]);
        let host = Identity::from_seed([11; 32]);
        let (viewer_end, host_end) = tokio::join!(
            handshake_initiator(Frames::new(viewer_out, viewer_in), &viewer),
            handshake_responder(Frames::new(host_out, host_in), &host)
        );
        (viewer_end.unwrap(), host_end.unwrap())
    }

    #[tokio::test]
    async fn handshake_then_messages_round_trip() {
        let viewer = Identity::from_seed([10; 32]);
        let host = Identity::from_seed([11; 32]);
        let (a, b) = Frames::memory_pair();
        let (viewer_end, host_end) = tokio::join!(
            handshake_initiator(a, &viewer),
            handshake_responder(b, &host)
        );
        let (mut viewer_end, mut host_end) = (viewer_end.unwrap(), host_end.unwrap());
        // Each knows the other by the Ed25519 key state.toml keeps.
        assert_eq!(viewer_end.remote_public_key(), host.public_key());
        assert_eq!(host_end.remote_public_key(), viewer.public_key());
        for message in every_message() {
            viewer_end.send(&message).await.unwrap();
            assert_eq!(host_end.recv().await.unwrap(), message);
            host_end.send(&message).await.unwrap();
            assert_eq!(viewer_end.recv().await.unwrap(), message);
        }
        // A key frame far bigger than one Noise message (65,535 bytes) goes in pieces.
        let big = Message::Video {
            screen: 0,
            ts: 1,
            keyframe: true,
            au: (0..300_000u32).map(|i| i as u8).collect(),
        };
        host_end.send(&big).await.unwrap();
        assert_eq!(viewer_end.recv().await.unwrap(), big);
    }

    #[tokio::test]
    async fn tampered_frame_ends_session() {
        // Review Focus 1: one ciphertext byte flipped by the relay or the network.
        let (mut viewer, mut host) = sessions_through(|number, mut frame| {
            if number == 3 {
                let middle = frame.len() / 2;
                frame[middle] ^= 0x01;
            }
            vec![frame]
        })
        .await;
        viewer.send(&Message::Blank { on: true }).await.unwrap();
        assert_eq!(host.recv().await.unwrap(), Message::Blank { on: true });
        viewer.send(&Message::Blank { on: false }).await.unwrap();
        assert_eq!(host.recv().await, Err(LinkError::Tampered));
        // The session is over: nothing more is read or sent, and the viewer hears so.
        assert_eq!(host.recv().await, Err(LinkError::Closed));
        assert_eq!(
            host.send(&Message::Blank { on: true }).await,
            Err(LinkError::Closed)
        );
        assert_eq!(viewer.recv().await, Err(LinkError::Closed));
    }

    #[tokio::test]
    async fn a_replayed_frame_ends_session() {
        // A frame sent twice decrypts once: Noise's nonce says the copy is out of order.
        let (mut viewer, mut host) = sessions_through(|number, frame| {
            if number == 2 {
                vec![frame.clone(), frame]
            } else {
                vec![frame]
            }
        })
        .await;
        viewer.send(&Message::Blank { on: true }).await.unwrap();
        assert_eq!(host.recv().await.unwrap(), Message::Blank { on: true });
        assert_eq!(host.recv().await, Err(LinkError::Tampered));
    }

    #[tokio::test]
    async fn oversized_frames_are_refused() {
        // A frame longer than any Noise message is refused, and the session ends.
        let (mut viewer, mut host) = sessions_through(|number, frame| {
            if number == 2 {
                vec![vec![0; 70_000]]
            } else {
                vec![frame]
            }
        })
        .await;
        viewer.send(&Message::Blank { on: true }).await.unwrap();
        assert!(matches!(host.recv().await, Err(LinkError::Protocol(_))));
        assert_eq!(host.recv().await, Err(LinkError::Closed));
        // A message over 16 MiB is never sent at all.
        let huge = Message::Clipboard {
            text: "x".repeat(16 * 1024 * 1024 + 1),
        };
        assert!(matches!(
            viewer.send(&huge).await,
            Err(LinkError::Protocol(_))
        ));
    }

    /// A responder holding `me`'s key that says, in its handshake, that it is `claimed`.
    async fn lying_responder(mut frames: Frames, me: Identity, claimed: [u8; 32]) {
        let secret = me.noise_secret();
        let mut handshake = snow::Builder::new(PATTERN.parse().unwrap())
            .local_private_key(&secret)
            .unwrap()
            .prologue(PROLOGUE)
            .unwrap()
            .build_responder()
            .unwrap();
        let (mut out, mut payload) = (vec![0; MAX_NOISE], vec![0; MAX_NOISE]);
        let first = frames.recv().await.unwrap();
        handshake.read_message(&first, &mut payload).unwrap();
        let written = handshake.write_message(&claimed, &mut out).unwrap();
        let _ = frames.send(out[..written].to_vec()).await;
    }

    #[tokio::test]
    async fn a_noise_key_that_isnt_the_claimed_identity_is_refused() {
        // A PC holding one key mustn't pass as another, say one Always allowed.
        let viewer = Identity::from_seed([20; 32]);
        let liar = Identity::from_seed([21; 32]);
        let allowed = Identity::from_seed([22; 32]);
        let (a, b) = Frames::memory_pair();
        tokio::spawn(lying_responder(b, liar, allowed.public_key()));
        let refused = handshake_initiator(a, &viewer).await;
        assert!(
            matches!(refused, Err(LinkError::Protocol(_))),
            "{refused:?}"
        );
    }
}
