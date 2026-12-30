//! The frames of one Link connection (DESIGN 7.9, D-28): each frame is one Noise message,
//! carried as one WebSocket binary frame on the LAN or through the relay. Every transport
//! comes down to two channels, so the session above never knows which it rides on.

use tokio::sync::mpsc;

use crate::LinkError;

/// Frames waiting either way before the side that sends them waits.
const FRAMES_QUEUED: usize = 16;

/// One connection's frames: going out, and coming in. When the far side goes, `recv`
/// says `Closed`; dropping this closes the connection.
#[derive(Debug)]
pub struct Frames {
    out: Option<mpsc::Sender<Vec<u8>>>,
    incoming: mpsc::Receiver<Vec<u8>>,
}

impl Frames {
    /// Frames sent on `out`, received from `incoming`.
    pub fn new(out: mpsc::Sender<Vec<u8>>, incoming: mpsc::Receiver<Vec<u8>>) -> Frames {
        Frames {
            out: Some(out),
            incoming,
        }
    }

    /// Two ends joined in memory, for tests and for a session within one process.
    pub fn memory_pair() -> (Frames, Frames) {
        let (a_out, b_in) = mpsc::channel(FRAMES_QUEUED);
        let (b_out, a_in) = mpsc::channel(FRAMES_QUEUED);
        (Frames::new(a_out, a_in), Frames::new(b_out, b_in))
    }

    pub(crate) async fn send(&mut self, frame: Vec<u8>) -> Result<(), LinkError> {
        let out = self.out.as_ref().ok_or(LinkError::Closed)?;
        out.send(frame).await.map_err(|_| LinkError::Closed)
    }

    pub(crate) async fn recv(&mut self) -> Result<Vec<u8>, LinkError> {
        self.incoming.recv().await.ok_or(LinkError::Closed)
    }

    /// Frames still waiting to go out: the network is that far behind.
    pub(crate) fn queued(&self) -> usize {
        self.out
            .as_ref()
            .map_or(0, |out| out.max_capacity() - out.capacity())
    }

    /// Ends the connection both ways: the far side hears `Closed`.
    pub(crate) fn close(&mut self) {
        self.out = None;
        self.incoming.close();
    }
}
